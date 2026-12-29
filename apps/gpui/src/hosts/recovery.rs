//! Remote repairs use the same strict SSH options and Host check as the list.
//! The dialog holds the exact login, key and session names it presented.
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

use crate::i18n::{fill, tr};
use skiff_client::{
    host::{
        check::{self, CheckInput, Fix, Report, Row, State},
        install::{self, Progress, Updated},
        keys::{self, LocalKey, Scanned, StepError},
        known::{self, KnownHost},
        ssh::SshOptions,
    },
    skipper::CLI_VERSION as VERSION,
};
use skiff_host_api::HostId;

#[derive(Default)]
pub struct Recovery {
    pub host: Option<KnownHost>,
    pub busy: Option<Fix>,
    pub scan: Option<Scanned>,
    pub reinstall: bool,
    pub ending: Option<(String, Vec<String>)>,
    pub log: Option<Arc<Mutex<Log>>>,
    pub result: Option<RowResult>,
}

pub struct RowResult {
    pub text: String,
    pub output: String,
    pub retry: Option<Fix>,
}

pub struct Log {
    pub start: Instant,
    pub step: u8,
    pub lines: Vec<String>,
    upload: Option<(usize, String)>,
    pub stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Log {
    pub fn new(stop: tokio::sync::oneshot::Sender<()>) -> Self {
        Self {
            start: Instant::now(),
            step: 0,
            lines: Vec::new(),
            upload: None,
            stop: Some(stop),
        }
    }

    pub fn push(&mut self, event: Progress) {
        let text = match event {
            Progress::Step { n, text } => {
                self.step = self.step.max(n);
                if n == 3 {
                    self.upload = Some((
                        self.lines.len(),
                        format!("{:.1}  {text}", self.start.elapsed().as_secs_f32()),
                    ));
                }
                text
            }
            Progress::Line { text } => text,
            Progress::Sent { sent, total } => {
                if let Some((i, title)) = &self.upload {
                    let mb = |n: u64| n as f64 / 1048576.;
                    self.lines[*i] = format!("{title}  {:.1} / {:.1} MB", mb(sent), mb(total));
                }
                return;
            }
        };
        self.lines
            .push(format!("{:.1}  {text}", self.start.elapsed().as_secs_f32()));
    }
}

pub enum Done {
    Scan(Scanned),
    MadeKey,
    Reveal(PathBuf),
    Key(Option<keys::Installed>),
    Linger(bool),
    Installed(String, bool),
    End(String, Vec<String>),
}

pub fn input(h: &KnownHost, memo: &super::Memo) -> Result<CheckInput, String> {
    Ok(CheckInput {
        target: h.target_with(None),
        name: h.name.clone(),
        pin: h.host_id.clone().map(HostId::try_from).transpose()?,
        forward_dir: known::forward_dir(&h.id),
        home: dirs::home_dir(),
        agent: true,
        installed: memo.key.clone(),
        version: VERSION.into(),
        build: None,
        linger_refused: memo.linger_refused,
        update_failed: None,
    })
}

fn beside() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_owned())
}

pub async fn report(mut input: CheckInput, options: &SshOptions) -> Report {
    if cfg!(debug_assertions) {
        input.build = tokio::task::spawn_blocking(|| install::dev_build(&beside()?).ok())
            .await
            .ok()
            .flatten();
    }
    check::check(&input, options).await
}

pub fn offered(h: &KnownHost, r: &Report, fix: Fix, reinstall: bool) -> bool {
    let row = r
        .rows
        .iter()
        .any(|l| l.fix == Some(fix) && matches!(l.state, State::Failed | State::Warning));
    if !matches!(
        fix,
        Fix::InstallSkiff | Fix::UpdateSkiff | Fix::StartSkiff | Fix::TurnOnLinger
    ) {
        return row;
    }
    if r.host_id
        .as_ref()
        .is_some_and(|id| HostId::try_from(id.clone()).is_err())
        || (h.host_id.is_some()
            && r.host_id.is_none()
            && matches!(fix, Fix::UpdateSkiff | Fix::TurnOnLinger))
        || r.platform.is_none()
        || h.host_id
            .as_ref()
            .zip(r.host_id.as_ref())
            .is_some_and(|(pin, id)| pin != id)
        || r.rows
            .iter()
            .any(|l| l.row == Row::Projects && l.state == State::Warning && l.fix.is_none())
    {
        return false;
    }
    if fix == Fix::UpdateSkiff && reinstall {
        return r
            .installed
            .as_deref()
            .is_some_and(|v| !check::newer(v, VERSION))
            && r.host_id.is_some();
    }
    row
}

pub fn unchanged(path: &Path, h: &KnownHost) -> Result<(), String> {
    if known::load(path).map_err(|e| e.to_string())?.find(&h.id) != Some(h) {
        return Err(format!(
            "Skiff cannot read the state of {}. Check again.",
            h.name
        ));
    }
    Ok(())
}

pub struct Request {
    pub h: KnownHost,
    pub file: PathBuf,
    pub options: SshOptions,
    pub input: CheckInput,
    pub checked: Report,
    pub fix: Fix,
    pub reinstall: bool,
    pub ending: Option<(String, Vec<String>)>,
    pub scan: Option<Scanned>,
    pub secret: String,
}

impl Request {
    pub async fn run(self, step: install::Steps<'_>) -> Result<Done, String> {
        let Self {
            h,
            file,
            options,
            input,
            checked,
            fix,
            reinstall,
            ending,
            scan,
            secret,
        } = self;
        unchanged(&file, &h)?;
        let target = h.target_with(None);
        let name = &h.name;
        let stale = || format!("Skiff cannot read the state of {name}. Check again.");
        if !offered(&h, &checked, fix, reinstall) {
            return Err(stale());
        }
        if matches!(fix, Fix::TrustKey | Fix::ReviewKey) {
            let home = dirs::home_dir().ok_or("This computer gives Skiff no home folder.")?;
            let Some(scan) = scan else {
                let s = keys::scan_host_key(&target, &options, &home).await?;
                if s.fingerprints.is_empty() || (fix == Fix::ReviewKey && s.known.is_empty()) {
                    return Err(stale());
                }
                return Ok(Done::Scan(s));
            };
            // Check both sides again. Only the reviewed key can be written.
            let current = keys::scan_host_key(&target, &options, &home).await?;
            if current.fingerprints != scan.fingerprints
                || current.known != scan.known
                || current.name != scan.name
                || current.file != scan.file
            {
                return Err(stale());
            }
            unchanged(&file, &h)?;
            keys::trust_host_key(&scan, !scan.known.is_empty()).await?;
            return Ok(Done::Key(None));
        }
        if fix == Fix::MakeKey {
            let home = dirs::home_dir().ok_or("This computer gives Skiff no home folder.")?;
            let user = std::env::var("USER").unwrap_or_default();
            keys::make_key(&home, &format!("{user}@{} (Skiff)", crate::host_name())).await?;
            return Ok(Done::MadeKey);
        }
        if matches!(
            fix,
            Fix::UnlockKey | Fix::InstallKey | Fix::CopyPublicKey | Fix::FixPermissions
        ) {
            let home = dirs::home_dir().ok_or("This computer gives Skiff no home folder.")?;
            let key = keys::local_key(&target, &options, &home, true).await?;
            if fix == Fix::UnlockKey {
                if let LocalKey::Locked(path) = key {
                    keys::unlock_key(&path, secret).await?;
                }
                return Ok(Done::Key(None));
            }
            let line = match key {
                LocalKey::Ready(line) => line,
                LocalKey::Locked(_) => {
                    return Err("Your SSH key is locked. Unlock it first.".into());
                }
                LocalKey::None => {
                    return Err("This computer has no SSH key. Make one first.".into());
                }
            };
            if fix == Fix::CopyPublicKey {
                if let Some(path) = keys::public_key_file(&target, &options, &home, &line) {
                    return Ok(Done::Reveal(path));
                }
                let dir = dirs::cache_dir()
                    .ok_or("This computer has no cache folder.")?
                    .join("skiff");
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let path = dir.join("public-key.pub");
                std::fs::write(&path, format!("{line}\n")).map_err(|e| e.to_string())?;
                return Ok(Done::Reveal(path));
            }
            let cause = |e| match e {
                StepError::Refused => {
                    format!("The password did not work. Nothing changed on {name}.")
                }
                StepError::Other(e) => e,
            };
            if secret.is_empty() {
                return Err(stale());
            }
            unchanged(&file, &h)?;
            if fix == Fix::FixPermissions {
                keys::fix_key_file(&target, &options, keys::BY_PASSWORD, &line, secret)
                    .await
                    .map_err(cause)?;
                return Ok(Done::Key(None));
            }
            return keys::install_key(&target, &options, keys::BY_PASSWORD, &line, secret)
                .await
                .map(|v| Done::Key(Some(v)))
                .map_err(cause);
        }
        step(Progress::Step {
            n: 1,
            text: fill(tr("hosts.checkTitle"), &[("name", name)]),
        });
        let now = report(input, &options).await;
        if !offered(&h, &now, fix, reinstall)
            || now.platform != checked.platform
            || now.host_id != checked.host_id
            || now.installed != checked.installed
        {
            return Err(stale());
        }
        let check::ProbeRun::Probed(p, _) = check::run_probe(&target, &options).await? else {
            return Err(stale());
        };
        let (Some(os), Some(arch)) = (p.bundle_os(), p.bundle_arch()) else {
            return Err(stale());
        };
        if now.platform != Some((os.into(), arch.into()))
            || p.managed_version() != now.installed.as_deref()
        {
            return Err(stale());
        }
        unchanged(&file, &h)?;
        if fix == Fix::InstallSkiff {
            if p.socket_live || p.managed.is_some() || !p.app.is_empty() {
                return Err(stale());
            }
        } else if p.managed.is_none() {
            return Err(stale());
        }
        if fix == Fix::TurnOnLinger {
            return install::linger(&target, &options)
                .await
                .map(|on| Done::Linger(!on));
        }
        if fix == Fix::StartSkiff {
            let out = install::start(&target, &options).await?;
            if !out.running {
                return Err(format!("skiffd on {name} stops right after it starts."));
            }
            if !out.host_running {
                return Err(format!(
                    "skiff-host on {name} stops right after it starts. Sessions work."
                ));
            }
            return Ok(Done::Linger(out.linger == "refused"));
        }
        step(Progress::Step {
            n: 2,
            text: format!("Get Skiff {VERSION} for {os} {arch}"),
        });
        let bundle = if cfg!(debug_assertions)
            && os == std::env::consts::OS
            && arch == std::env::consts::ARCH
            && let Some(dir) = beside().filter(|dir| install::dev_build(dir).is_ok())
        {
            install::dev_bundle(VERSION, arch, &dir).await?
        } else {
            install::download(VERSION, os, arch).await?
        };
        unchanged(&file, &h)?;
        if fix == Fix::InstallSkiff {
            let out = install::install(&target, &options, &bundle, VERSION, p.free_kb, name, step)
                .await?;
            let mut text = fill(tr("hosts.install.done"), &[("version", VERSION)]);
            if !out.cli_linked {
                text.push(' ');
                text.push_str(tr("hosts.install.cliTaken"));
            }
            return Ok(Done::Installed(text, out.linger == "refused"));
        }
        let have = p.managed_version().ok_or_else(stale)?;
        if fix != Fix::UpdateSkiff || check::newer(have, VERSION) {
            return Err(stale());
        }
        if let Some((from, sessions)) = &ending {
            let preview = install::preview(&target, &options).await?;
            if !preview.managed || have != from.as_str() || &preview.sessions != sessions {
                return Err(stale());
            }
        }
        let result = install::update(
            &target,
            &options,
            &bundle,
            VERSION,
            p.free_kb,
            name,
            ending.is_some(),
            reinstall,
            step,
        )
        .await?;
        let text = match result {
            Updated::NoHandover { from, sessions } => return Ok(Done::End(from, sessions)),
            Updated::Same => fill(tr("hosts.update.same"), &[("version", VERSION)]),
            Updated::Newer { from } => fill(
                tr("hosts.update.newer"),
                &[("version", &from), ("name", name)],
            ),
            Updated::Done { restarted, .. } => {
                let mut text = fill(tr("hosts.update.done"), &[("version", VERSION)]);
                if restarted {
                    text.push(' ');
                    text.push_str(tr("hosts.update.restarted"));
                }
                text
            }
        };
        Ok(Done::Installed(text, false))
    }
}

#[derive(Default)]
pub(crate) struct Dialog {
    pub go: bool,
    pub running: bool,
    pub locked: bool,
    pub count: Option<String>,
    pub progress: Option<gpui::AnyElement>,
    pub output: Option<String>,
}
