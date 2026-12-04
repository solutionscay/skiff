//! Transient user units keep each PTY's processes together across daemon exec.
use anyhow::Result;
use portable_pty::CommandBuilder;

#[cfg(target_os = "linux")]
mod linux {
    use anyhow::{bail, Context, Result};
    use portable_pty::CommandBuilder;
    use std::{ffi::OsString, process::Command, sync::OnceLock};

    const SLICE: &str = "skiff-sessions.slice";

    fn manager(tool: &str) -> Command {
        let mut cmd = Command::new(tool);
        if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
            cmd.env("XDG_RUNTIME_DIR", skiff_core::socket::runtime_dir());
        }
        cmd
    }

    pub fn protect_daemon() -> Result<()> {
        // A CLI or a GUI started inside a session can start the daemon too.
        if std::fs::read_to_string("/proc/self/cgroup")?.contains("/skiff-sessions.slice/") {
            let scope = format!("skiffd-{}.scope", std::process::id());
            let result = manager("busctl")
                .args([
                    "--user",
                    "call",
                    "org.freedesktop.systemd1",
                    "/org/freedesktop/systemd1",
                    "org.freedesktop.systemd1.Manager",
                    "StartTransientUnit",
                    "ssa(sv)a(sa(sv))",
                    &scope,
                    "fail",
                    "2",
                    "Slice",
                    "s",
                    "app.slice",
                    "PIDs",
                    "au",
                    "1",
                    &std::process::id().to_string(),
                    "0",
                ])
                .output()?;
            if !result.status.success() {
                bail!(
                    "move skiffd out of {SLICE}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
        // Lowering the inherited score can require CAP_SYS_RESOURCE. Session
        // programs also raise their own score, including on an unprivileged login.
        if let Ok(score) = std::fs::read_to_string("/proc/self/oom_score_adj") {
            if score.trim().parse::<i32>().is_ok_and(|score| score > -200) {
                let _ = std::fs::write("/proc/self/oom_score_adj", "-200");
            }
        }
        Ok(())
    }

    fn configure() -> Result<bool> {
        let available = manager("systemctl")
            .args(["--user", "show-environment"])
            .output();
        if !available.is_ok_and(|out| out.status.success()) {
            return Ok(false);
        }
        let out = manager("systemctl")
            .args([
                "--user",
                "set-property",
                "--runtime",
                SLICE,
                "TasksMax=8192",
                "MemoryHigh=70%",
            ])
            .output()
            .context("set Skiff session limits")?;
        if !out.status.success() {
            bail!(
                "set {SLICE} limits: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Ok(true)
    }

    pub fn prepare(cmd: &mut CommandBuilder) -> Result<Option<String>> {
        static MANAGED: OnceLock<bool> = OnceLock::new();
        let managed = match MANAGED.get() {
            Some(value) => *value,
            None => {
                let value = configure()?;
                let _ = MANAGED.set(value);
                value
            }
        };
        if !managed {
            return Ok(None);
        }
        let unit = format!("skiff-session-{}.scope", uuid::Uuid::new_v4().simple());
        let daemon_score: i32 = std::fs::read_to_string("/proc/self/oom_score_adj")?
            .trim()
            .parse()?;
        let score = (daemon_score + 300).min(1000).to_string();
        let args = cmd.get_argv_mut();
        let program = std::mem::take(args);
        args.extend(
            [
                "systemd-run",
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--slice",
                SLICE,
                "--unit",
                &unit,
                "--property=KillSignal=SIGHUP",
                "--property=TimeoutStopSec=3s",
                "--",
                "/bin/sh",
                "-c",
                "echo \"$1\" > /proc/self/oom_score_adj || exit 1; shift; exec \"$@\"",
                "skiff",
                &score,
            ]
            .into_iter()
            .map(OsString::from),
        );
        args.extend(program);
        if cmd.get_env("XDG_RUNTIME_DIR").is_none() {
            cmd.env("XDG_RUNTIME_DIR", skiff_core::socket::runtime_dir());
        }
        Ok(Some(unit))
    }

    pub fn stop(unit: &str) -> bool {
        match manager("systemctl")
            .args(["--user", "--no-block", "stop", unit])
            .output()
        {
            Ok(out) if out.status.success() => true,
            _ => false, // A collected unit or a launch that has not registered yet.
        }
    }
}

pub(super) fn prepare(cmd: &mut CommandBuilder) -> Result<Option<String>> {
    #[cfg(target_os = "linux")]
    return linux::prepare(cmd);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cmd;
        Ok(None)
    }
}

pub(super) fn stop(unit: Option<&str>) -> bool {
    #[cfg(target_os = "linux")]
    return unit.is_some_and(linux::stop);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = unit;
        false
    }
}

pub fn protect_daemon() -> Result<()> {
    #[cfg(target_os = "linux")]
    linux::protect_daemon()?;
    Ok(())
}
