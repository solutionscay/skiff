//! GPUI updates belong to the local window, independent of the active Host.
mod linux;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    time::Duration,
};

use gpui::{AppContext, Context};

use crate::{
    Workspace,
    i18n::{fill, tr},
    menubar::Info,
};
use linux::{Install, Offer, Package};

const CHECKS: &str = "desktop_update_checks";
const DOWNLOADS: &str = "desktop_update_downloads";

fn switches(checks: Option<&str>, downloads: Option<&str>) -> (bool, bool) {
    (checks != Some("false"), downloads == Some("true"))
}

pub(crate) fn preferences() -> (bool, bool, bool) {
    let available = !cfg!(any(test, debug_assertions))
        && cfg!(target_arch = "x86_64")
        && linux::public_key().is_some();
    let (checks, downloads) = switches(
        crate::store::get(CHECKS).as_deref(),
        crate::store::get(DOWNLOADS).as_deref(),
    );
    (available, checks, downloads)
}

/// One check after launch and then hourly. Never open a dialog on a timer.
pub(crate) fn schedule(cx: &mut Context<Workspace>) {
    cx.spawn(async move |this, cx| {
        loop {
            if this
                .update(cx, |view, cx| view.scheduled_check(cx))
                .is_err()
            {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3600))
                .await;
        }
    })
    .detach();
}

#[derive(Default)]
pub(crate) struct Updater {
    state: State,
    pub selected: Choice,
    /// The failure dialog shows its details.
    pub details: bool,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Choice {
    #[default]
    Close,
    Primary,
    Notes,
    Details,
}

/// What a running update tells the dialog.
#[derive(Default)]
struct Run {
    phase: AtomicU8,
    done: AtomicU64,
    total: AtomicU64,
}

const INSTALLING: u8 = 1;
const RESTARTING: u8 = 2;

impl Run {
    fn word(&self) -> &'static str {
        match self.phase.load(Ordering::Relaxed) {
            INSTALLING => "update.installing",
            RESTARTING => "update.restarting",
            _ => "update.downloading",
        }
    }

    /// The download has most of the bar. The two short steps share the rest.
    fn percent(&self) -> f32 {
        match self.phase.load(Ordering::Relaxed) {
            INSTALLING => 90.,
            RESTARTING => 100.,
            _ => {
                let total = self.total.load(Ordering::Relaxed);
                if total == 0 {
                    return 0.;
                }
                self.done.load(Ordering::Relaxed) as f32 / total as f32 * 80.
            }
        }
    }
}

/// One failure line. `detail` and the file are behind Show details.
struct Fault {
    line: &'static str,
    detail: &'static str,
    /// Retry continues this update. Without it, Retry checks again.
    offer: Option<Offer>,
    path: Option<PathBuf>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Off(&'static str),
    Checking {
        automatic: bool,
    },
    Current,
    Available(Offer),
    /// The automatic download of a scheduled check.
    Downloading(Offer),
    Ready(Offer, PathBuf),
    Updating(Offer, Arc<Run>),
    /// The update is installed and Skiff did not restart.
    Installed(Offer),
    Restarting(Offer),
    Quit,
    Opening(Offer),
    Failed(Fault),
}

pub(crate) struct Panel {
    pub tag: &'static str,
    pub title: String,
    pub line: String,
    pub failed: bool,
    /// The release notes address.
    pub notes: Option<String>,
    /// The status word and the percent of the bar.
    pub progress: Option<(&'static str, f32)>,
    /// The lines under Show details.
    pub details: Vec<String>,
    pub action: Option<&'static str>,
    pub close: &'static str,
}

impl Updater {
    /// A check the person asked for. Its result opens the dialog.
    pub fn checking(&self) -> bool {
        matches!(self.state, State::Checking { automatic: false })
    }

    pub fn badge(&self) -> Option<&'static str> {
        match &self.state {
            State::Checking { automatic: false } => Some(tr("update.tagChecking")),
            State::Available(_) | State::Ready(..) => Some(tr("daemon.badgeUpdate")),
            State::Updating(_, run) => Some(tr(run.word())),
            State::Installed(_) => Some(tr("gpui.updateInstalled")),
            State::Restarting(_) => Some(tr("update.restarting")),
            _ => None,
        }
    }

    pub fn dismiss(&mut self) {
        if !self.busy() && !matches!(self.state, State::Installed(_)) {
            *self = Self::default();
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.state,
            State::Checking { .. }
                | State::Downloading(_)
                | State::Opening(_)
                | State::Updating(..)
                | State::Restarting(_)
        )
    }

    /// The stops of the dialog, in Tab order.
    fn stops(&self) -> Vec<Choice> {
        let panel = self.panel();
        let mut stops = Vec::new();
        if panel.notes.is_some() {
            stops.push(Choice::Notes);
        }
        if !panel.details.is_empty() {
            stops.push(Choice::Details);
        }
        stops.push(Choice::Close);
        if panel.action.is_some() {
            stops.push(Choice::Primary);
        }
        stops
    }

    pub fn tab(&mut self, back: bool) {
        let stops = self.stops();
        let at = stops.iter().position(|stop| *stop == self.selected);
        let step = if back { stops.len() - 1 } else { 1 };
        self.selected = stops[at.map_or(0, |at| (at + step) % stops.len())];
    }

    /// The keys start on the action, or on the one button.
    fn settle(&mut self) {
        self.selected = if self.panel().action.is_some() {
            Choice::Primary
        } else {
            Choice::Close
        };
    }

    pub fn panel(&self) -> Panel {
        let versioned = |key, version: &str| fill(tr(key), &[("version", version)]);
        let current = env!("CARGO_PKG_VERSION");
        let mut panel = Panel {
            tag: "update.tagUpdate",
            title: String::new(),
            line: String::new(),
            failed: false,
            notes: None,
            progress: None,
            details: Vec::new(),
            action: None,
            close: "update.close",
        };
        // Each state with an offer has the same title, line and link.
        let offered = |panel: &mut Panel, offer: &Offer| {
            panel.title = versioned("update.availableTitle", &offer.version.to_string());
            panel.line = versioned("update.youHave", current);
            panel.notes = Some(offer.notes_url());
            panel.close = "update.later";
        };
        match &self.state {
            State::Off(reason) => {
                panel.tag = "update.tagOff";
                panel.title = tr("update.offTitle").into();
                panel.line = tr(reason).into();
            }
            State::Checking { .. } => {
                panel.tag = "update.tagChecking";
                panel.title = tr("update.checkingTitle").into();
            }
            State::Current => {
                panel.tag = "update.tagLatest";
                panel.title = tr("update.latestTitle").into();
                panel.line = versioned("gpui.noNewer", current);
            }
            State::Available(offer) => {
                offered(&mut panel, offer);
                panel.action = Some("update.action");
            }
            State::Ready(offer, _) if offer.package.native() => {
                offered(&mut panel, offer);
                panel.action = Some("update.action");
            }
            // Skiff cannot replace an AppImage or an archive. The person does.
            State::Ready(offer, path) => {
                let key = if offer.package == Package::AppImage {
                    "gpui.runImage"
                } else {
                    "gpui.extractArchive"
                };
                offered(&mut panel, offer);
                panel.title = versioned("update.readyTitle", &offer.version.to_string());
                panel.line = fill(tr(key), &[("path", &path.display().to_string())]);
                panel.action = Some("menu.showInFileManager");
            }
            State::Downloading(offer) => {
                offered(&mut panel, offer);
                panel.progress = Some(("update.downloading", 0.));
                panel.close = "update.hide";
            }
            State::Updating(offer, run) => {
                offered(&mut panel, offer);
                panel.progress = Some((run.word(), run.percent()));
                panel.close = "update.hide";
            }
            State::Restarting(offer) => {
                offered(&mut panel, offer);
                panel.progress = Some(("update.restarting", 100.));
                panel.close = "update.hide";
            }
            State::Opening(offer) => {
                offered(&mut panel, offer);
                panel.title = versioned("update.readyTitle", &offer.version.to_string());
                panel.line = tr("gpui.opening").into();
                panel.close = "update.hide";
            }
            State::Installed(offer) => {
                panel.title = versioned("gpui.installed", &offer.version.to_string());
                panel.line = tr("gpui.restartFailed").into();
                panel.action = Some("gpui.restartApp");
            }
            State::Failed(fault) => {
                panel.tag = "update.failed";
                panel.failed = true;
                panel.title = tr(fault.line).into();
                panel.details.push(tr(fault.detail).into());
                panel
                    .details
                    .extend(fault.path.as_ref().map(|path| path.display().to_string()));
                panel.action = Some("update.retry");
            }
            State::Idle | State::Quit => unreachable!(),
        }
        panel.tag = tr(panel.tag);
        panel.action = panel.action.map(tr);
        panel.close = tr(panel.close);
        if let Some((word, _)) = &mut panel.progress {
            *word = tr(word);
        }
        panel
    }
}

/// Download, install and restart, with no question between the steps.
/// A canceled system prompt returns to the offer.
fn run_update(offer: Offer, path: Option<PathBuf>, run: &Run, test_socket: bool) -> State {
    let fault = |line, detail, offer: Option<Offer>, path: Option<PathBuf>| {
        State::Failed(Fault {
            line,
            detail,
            offer,
            path,
        })
    };
    let path = match path {
        Some(path) => path,
        None => {
            let seen = |done, total: Option<u64>| {
                run.done.store(done, Ordering::Relaxed);
                run.total.store(total.unwrap_or(0), Ordering::Relaxed);
            };
            match offer.download(seen) {
                Ok(path) => path,
                Err(_) => {
                    return fault("update.failDownload", "gpui.downloadFailed", Some(offer), None);
                }
            }
        }
    };
    if !offer.package.native() {
        return State::Ready(offer, path);
    }
    run.phase.store(INSTALLING, Ordering::Relaxed);
    let install = "update.failInstall";
    match offer.install(&path) {
        Install::Installed => {}
        Install::Cancelled => return State::Ready(offer, path),
        Install::Authorization => {
            return fault(install, "gpui.authFailed", Some(offer), Some(path));
        }
        Install::Failed => return fault(install, "gpui.installFailed", Some(offer), Some(path)),
        // Retry downloads the file again.
        Install::Invalid => return fault(install, "gpui.invalidPackage", Some(offer), None),
        Install::Unconfirmed => return fault(install, "gpui.unconfirmed", None, None),
    }
    run.phase.store(RESTARTING, Ordering::Relaxed);
    if offer.restart(test_socket).is_ok() {
        State::Quit
    } else {
        State::Installed(offer)
    }
}

impl Workspace {
    pub(crate) fn set_update_preference(
        &mut self,
        checks: bool,
        on: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (key, value) = if checks {
            (CHECKS, Some(if on { "true" } else { "false" }))
        } else {
            (DOWNLOADS, on.then_some("true"))
        };
        if crate::store::try_set(key, value).is_err() {
            return false;
        }
        if on {
            self.scheduled_check(cx);
        }
        true
    }

    fn scheduled_check(&mut self, cx: &mut Context<Self>) {
        if !matches!(preferences(), (true, true, _))
            || self.info == Some(Info::Updates)
            || matches!(self.updater.state, State::Installed(_))
            || self.updater.busy()
        {
            return;
        }
        self.begin_check(true, cx);
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        // No dialog while the check runs. The menu item and the badge show it.
        if let State::Checking { automatic } = &mut self.updater.state {
            *automatic = false;
            return;
        }
        let shown = self.info == Some(Info::Updates);
        let keep = self.updater.busy()
            || matches!(self.updater.state, State::Installed(_))
            || (!shown
                && matches!(
                    self.updater.state,
                    State::Available(_) | State::Ready(..) | State::Failed(_)
                ));
        if keep {
            self.show_update();
            return;
        }
        if shown {
            self.close_info();
        }
        self.begin_check(false, cx);
        if !self.updater.busy() {
            self.show_update();
        }
    }

    /// Open the dialog on the current state. An offer has the keys on its action.
    fn show_update(&mut self) {
        self.open_info(Info::Updates);
        self.updater.settle();
    }

    fn begin_check(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if cfg!(any(test, debug_assertions)) {
            self.updater.state = State::Off("gpui.development");
        } else if !cfg!(target_arch = "x86_64") {
            self.updater.state = State::Off("gpui.unsupportedPackage");
        } else if let Some(key) = linux::public_key() {
            self.update_job(State::Checking { automatic }, cx, move || {
                let Ok(package) = Package::installed() else {
                    return State::Off("gpui.unsupportedPackage");
                };
                match linux::check(key, package) {
                    Ok(Some(offer)) => State::Available(offer),
                    Ok(None) => State::Current,
                    Err(_) => State::Failed(Fault {
                        line: "update.failCheck",
                        detail: "gpui.checkFailed",
                        offer: None,
                        path: None,
                    }),
                }
            });
        } else {
            self.updater.state = State::Off("gpui.noUpdateKey");
        }
    }

    pub(crate) fn update_action(&mut self, choice: Choice, cx: &mut Context<Self>) {
        cx.notify();
        match choice {
            Choice::Close => return self.close_info(),
            Choice::Details => {
                self.updater.details = !self.updater.details;
                return;
            }
            Choice::Notes => {
                if !cfg!(debug_assertions)
                    && let Some(url) = self.updater.panel().notes
                {
                    cx.background_spawn(async move {
                        let _ = skiff_core::open::open_url(&url);
                    })
                    .detach();
                }
                return;
            }
            Choice::Primary => {}
        }
        match std::mem::take(&mut self.updater.state) {
            State::Available(offer) => self.start_update(offer, None, cx),
            State::Ready(offer, path) if offer.package.native() => {
                self.start_update(offer, Some(path), cx);
            }
            State::Ready(offer, path) => {
                let job = offer.clone();
                self.update_job(State::Opening(offer), cx, move || {
                    if job.open(&path).is_ok() {
                        State::Idle
                    } else {
                        State::Failed(Fault {
                            line: "update.failOpen",
                            detail: "gpui.openFailed",
                            offer: None,
                            path: Some(path),
                        })
                    }
                });
            }
            State::Installed(offer) => {
                let job = offer.clone();
                let test_socket = self.mode == crate::launch::Mode::Test;
                self.update_job(State::Restarting(offer), cx, move || {
                    if job.restart(test_socket).is_ok() {
                        State::Quit
                    } else {
                        State::Installed(job)
                    }
                });
            }
            State::Failed(Fault {
                offer: Some(offer),
                path,
                ..
            }) => self.start_update(offer, path, cx),
            State::Failed(_) => self.check_for_updates(cx),
            state => self.updater.state = state,
        }
    }

    /// One press runs the whole update. The dialog shows its progress.
    fn start_update(&mut self, offer: Offer, path: Option<PathBuf>, cx: &mut Context<Self>) {
        let run = Arc::new(Run::default());
        let test_socket = self.mode == crate::launch::Mode::Test;
        let (job, shared) = (offer.clone(), run.clone());
        self.update_job(State::Updating(offer, run), cx, move || {
            run_update(job, path, &shared, test_socket)
        });
        // The worker moves the bar. The window draws it while the update runs.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    matches!(this.updater.state, State::Updating(..))
                });
                if !running.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn download_update(&mut self, offer: Offer, cx: &mut Context<Self>) {
        let job = offer.clone();
        self.update_job(State::Downloading(offer), cx, move || {
            match job.automatic_download() {
                Ok(path) => State::Ready(job, path),
                Err(_) => State::Available(job),
            }
        });
    }

    fn update_job(
        &mut self,
        state: State,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> State + Send + 'static,
    ) {
        self.updater.state = state;
        self.updater.selected = Choice::Close;
        self.updater.details = false;
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let state = task.await;
            let _ = this.update(cx, |this, cx| {
                // Read both switches again after the network request. A scheduled
                // check can download a verified offer but can never open it.
                if matches!(this.updater.state, State::Checking { automatic: true }) {
                    let (_, checks, downloads) = preferences();
                    if checks
                        && downloads
                        && let State::Available(offer) = state
                    {
                        this.download_update(offer, cx);
                        cx.notify();
                        return;
                    }
                    if this.info != Some(Info::Updates)
                        && (!checks || !matches!(state, State::Available(_)))
                    {
                        this.updater.state = State::Idle;
                        cx.notify();
                        return;
                    }
                }
                if matches!(state, State::Quit) {
                    cx.quit();
                    return;
                }
                let asked = this.updater.checking();
                this.updater.state = state;
                if asked {
                    this.show_update();
                } else if this.info == Some(Info::Updates)
                    && !matches!(this.updater.state, State::Idle)
                {
                    this.updater.settle();
                }
                if matches!(this.updater.state, State::Idle) && this.info == Some(Info::Updates) {
                    this.close_info();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::switches;

    #[test]
    fn checks_default_on_and_downloads_require_opt_in() {
        assert_eq!(switches(None, None), (true, false));
        assert_eq!(switches(Some("false"), Some("true")), (false, true));
        assert_eq!(switches(Some("true"), Some("false")), (true, false));
        assert_eq!(switches(Some(""), None), (true, false));
    }
}
