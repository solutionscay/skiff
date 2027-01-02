//! A private PTY with no session registry entry, input, log or shell handoff.
use std::{
    io::{self, Read},
    os::fd::AsRawFd,
    time::{Duration, Instant},
};

use anyhow::{anyhow, bail, Context, Result};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use skiff_core::{config, project, session::SessionSpec, tasks};

use super::{cleanup::Pending, launch, SessionPool};
use crate::{pty::Pty, screen::Screen};

impl SessionPool {
    pub(crate) fn check_task(&self, token: String, name: Option<String>) -> Result<()> {
        let Some(name) = name else {
            self.task_checks.lock().unwrap().remove(&token);
            return Ok(());
        };
        let _change = self.change()?;
        if !self.task_checks.lock().unwrap().insert(token.clone()) {
            bail!("Task check already running");
        }
        let result = check(&name, || !self.task_checks.lock().unwrap().contains(&token));
        self.task_checks.lock().unwrap().remove(&token);
        result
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
