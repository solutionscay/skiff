//! A private PTY with no session registry entry, input, log or shell handoff.
use std::{
    io::{self, Read},
    os::fd::AsRawFd,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use skiff_core::{config, project, session::SessionSpec, tasks};

use super::{cleanup::Pending, launch, SessionPool};
use crate::{pty::Pty, screen::Screen};

// Start and cancel use separate Host connections. Keep an unmatched cancel
// longer than the Host's three-second request timeout.
const CANCEL_TTL: Duration = Duration::from_secs(10);

pub(super) enum State {
    Active,
    Cancelled,
    EarlyCancel(Instant),
}

/// Owns the registration from admission through queueing and PTY cleanup.
pub(crate) struct TaskCheck {
    pool: Arc<SessionPool>,
    token: String,
    name: String,
}

impl SessionPool {
    /// Called on receipt, before any work is queued. A cancel never waits
    /// behind a start, even on the same connection.
    pub(crate) fn register_task_check(
        self: &Arc<Self>,
        token: String,
        name: Option<String>,
    ) -> Result<Option<TaskCheck>> {
        let mut checks = self.task_checks.lock().unwrap();
        let now = Instant::now();
        checks.retain(|_, state| !matches!(state, State::EarlyCancel(until) if *until <= now));
        let Some(name) = name else {
            match checks.get_mut(&token) {
                Some(state @ State::Active) => *state = State::Cancelled,
                Some(_) => {}
                None => {
                    checks.insert(token, State::EarlyCancel(now + CANCEL_TTL));
                }
            }
            return Ok(None);
        };
        match checks.get(&token) {
            Some(State::Active) => bail!("Task check already running"),
            Some(State::Cancelled | State::EarlyCancel(_)) => return Ok(None),
            None => {}
        }
        checks.insert(token.clone(), State::Active);
        Ok(Some(TaskCheck {
            pool: self.clone(),
            token,
            name,
        }))
    }
}

impl TaskCheck {
    fn cancelled(&self) -> bool {
        !matches!(
            self.pool.task_checks.lock().unwrap().get(&self.token),
            Some(State::Active)
        )
    }

    pub(crate) fn run(self) -> Result<()> {
        if self.cancelled() {
            return Ok(());
        }
        let _change = self.pool.change()?;
        check(&self.name, || self.cancelled())
    }
}

impl Drop for TaskCheck {
    fn drop(&mut self) {
        // Also releases a registration if the queue is full or disconnected.
        self.pool.task_checks.lock().unwrap().remove(&self.token);
    }
}

fn check(name: &str, cancelled: impl Fn() -> bool) -> Result<()> {
    let cfg = config::load()?;
    let dir = skiff_client::skipper::folder(&cfg)?;
    let agents = project::agents_in(&cfg.agents, |_, _| None);
    let start = tasks::start(&cfg.skiff_agent.tasks, &agents, name, None, &dir)?;
    let (first, rest) = start
        .words
        .split_first()
        .ok_or_else(|| anyhow!("Empty task command"))?;
    let alias = skiff_core::alias::expand(first);
    let program = alias.and_then(|a| a.first()).unwrap_or(first);
    let mut spec = SessionSpec {
        peek: true,
        cols: 120,
        rows: 40,
        env: start.env,
        ..Default::default()
    };
    spec.args
        .extend(alias.unwrap_or_default().iter().skip(1).cloned());
    spec.args.extend_from_slice(rest);
    spec.args
        .extend(skiff_client::cache::flags(&cfg, start.agent));
    let cwd = skiff_client::skipper::home()?;
    let (cmd, _) = launch::launch_command(&spec, program, &cwd, "");
    probe(cmd, spec.cols, spec.rows, cancelled).with_context(|| format!("Check {program}"))
}

fn probe(cmd: CommandBuilder, cols: u16, rows: u16, cancelled: impl Fn() -> bool) -> Result<()> {
    let pair = native_pty_system().openpty(PtySize {
        cols,
        rows,
        ..Default::default()
    })?;
    let mut reader = Pty::from_master(&*pair.master)?.reader()?;
    let fd = reader.as_raw_fd();
    // SAFETY: the private reader owns fd for the whole check.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut screen = Screen::new(cols, rows);
    if cancelled() {
        return Ok(());
    }
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);
    let pid = child.process_id().expect("Unix PTY child has a pid");
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut bytes = [0; 8192];
    loop {
        let ended = match exited(pid) {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.raw_os_error() == Some(libc::ECHILD) => return Err(e.into()),
            result => result,
        };
        // Drain buffered output even after exit. Bound each pass so continuous
        // output cannot prevent cancellation or extend the startup window.
        for _ in 0..8 {
            match reader.read(&mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    screen.feed(&bytes[..n]);
                }
            }
        }
        if !matches!(ended, Ok(false)) || cancelled() || Instant::now() >= deadline {
            // Stop helpers even if the command already exited. The unreaped
            // leader still pins the group id, so it cannot belong to another job.
            if let Some(mut pending) = Pending::capture(pid) {
                pending.signal(libc::SIGKILL);
            }
            unsafe { libc::kill(-(pid as i32), libc::SIGKILL) };
            let status = child.wait()?;
            if ended? && !status.success() {
                screen.end_sync();
                let tail = screen.tail_text(None, 4).join("\n");
                bail!("{status}\n{tail}");
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Observe exit without releasing the process group before cleanup.
fn exited(pid: u32) -> io::Result<bool> {
    // SAFETY: waitid writes to a valid siginfo and only observes our child.
    unsafe {
        let mut info = std::mem::zeroed::<libc::siginfo_t>();
        let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
        if libc::waitid(libc::P_PID, pid, &mut info, flags) < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(info.si_pid() != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_before_dispatch_prevents_a_late_start() {
        let pool = SessionPool::new();
        let start = || {
            pool.register_task_check("token".into(), Some("review".into()))
                .unwrap()
        };
        let cancel = || pool.register_task_check("token".into(), None).unwrap();

        assert!(cancel().is_none());
        assert!(
            start().is_none(),
            "a cancelled start must not enter the queue"
        );

        // Expire the unmatched cancellation without sleeping.
        pool.task_checks
            .lock()
            .unwrap()
            .insert("token".into(), State::EarlyCancel(Instant::now()));
        let queued = start().expect("the cancellation expired");
        assert!(cancel().is_none());
        assert!(queued.cancelled());
        queued.run().unwrap();
        assert!(pool.task_checks.lock().unwrap().is_empty());
    }

    #[test]
    fn only_early_failure_warns_with_the_terminal_tail() {
        let run = |script: &str| {
            let mut cmd = CommandBuilder::new("/bin/sh");
            cmd.args(["-c", script]);
            probe(cmd, 80, 24, || false)
        };
        let error = run("printf 'old\\na\\nb\\nc\\n\\033[31mbad model\\033[0m\\n' >&2; exit 7")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains('7') && error.ends_with("a\nb\nc\nbad model") && !error.contains("old"),
            "{error}"
        );
        run("exit 0").unwrap();
        run("read answer; exit 9").unwrap();

        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "sleep 5"]);
        let start = Instant::now();
        probe(cmd, 80, 24, || start.elapsed() >= Duration::from_millis(50)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
