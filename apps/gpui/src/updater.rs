//! GPUI updates belong to the local window, independent of the active Host.
mod linux;

use std::path::PathBuf;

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
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Choice {
    #[default]
    Close,
    Primary,
    Folder,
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
    Downloading(String),
    Ready(Offer, PathBuf),
    Installing,
    InstallStopped(Offer, PathBuf, &'static str),
    Installed(Offer, bool),
    Restarting,
    Quit,
    Opening,
    Failed(&'static str),
}

pub(crate) struct Panel {
    pub tag: &'static str,
    pub title: String,
    pub body: String,
    pub action: Option<&'static str>,
}

impl Updater {
    /// A check the person asked for. Its result opens the dialog.
    pub fn checking(&self) -> bool {
        matches!(self.state, State::Checking { automatic: false })
    }

    pub fn badge(&self) -> Option<&'static str> {
        match self.state {
            State::Checking { automatic: false } => Some(tr("update.tagChecking")),
            State::Available(_) | State::Ready(..) | State::InstallStopped(..) => {
                Some(tr("daemon.badgeUpdate"))
            }
            State::Installing => Some(tr("gpui.installing")),
            State::Installed(..) => Some(tr("gpui.updateInstalled")),
            State::Restarting => Some(tr("gpui.restarting")),
            _ => None,
        }
    }

    pub fn dismiss(&mut self) {
        if !self.busy() && !matches!(self.state, State::Installed(..)) {
            *self = Self::default();
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.state,
            State::Checking { .. }
                | State::Downloading(_)
                | State::Opening
                | State::Installing
                | State::Restarting
        )
    }

    pub fn manual(&self) -> bool {
        matches!(self.state, State::InstallStopped(..))
    }

    pub fn tab(&mut self, back: bool) {
        use Choice::{Close, Folder, Primary};
        self.selected = match (self.selected, back) {
            (Close, true) if self.manual() => Folder,
            (Close, _) if self.panel().action.is_some() => Primary,
            (Primary, false) if self.manual() => Folder,
            (Folder, true) => Primary,
            _ => Close,
        };
    }

    pub fn panel(&self) -> Panel {
        let versioned = |key, version: &str| fill(tr(key), &[("version", version)]);
        let current = env!("CARGO_PKG_VERSION");
        let (tag, title, body, action) = match &self.state {
            State::Off(reason) => (
                "update.tagOff",
                tr("update.offTitle").into(),
                tr(reason).into(),
                None,
            ),
            State::Checking { .. } => (
                "update.tagChecking",
                tr("update.checkingTitle").into(),
                versioned("update.checkingBody", current),
                None,
            ),
            State::Current => (
                "update.tagLatest",
                tr("update.latestTitle").into(),
                versioned("gpui.noNewer", current),
                None,
            ),
            State::Available(offer) => (
                "update.tagUpdate",
                versioned("update.title", &offer.version.to_string()),
                fill(tr("gpui.offer"), &[("package", offer.package.extension())]),
                Some("gpui.download"),
            ),
            State::Downloading(version) => (
                "update.tagUpdate",
                versioned("update.downloadingTitle", version),
                tr("gpui.verifying").into(),
                None,
            ),
            State::Ready(offer, path) => {
                let (body, action) = match offer.package {
                    Package::Deb | Package::Rpm => (tr("gpui.authorize").into(), "gpui.install"),
                    Package::AppImage | Package::Archive => {
                        let key = if offer.package == Package::AppImage {
                            "gpui.runImage"
                        } else {
                            "gpui.extractArchive"
                        };
                        (
                            fill(tr(key), &[("path", &path.display().to_string())]),
                            "menu.showInFileManager",
                        )
                    }
                };
                (
                    "update.tagUpdate",
                    versioned("update.readyTitle", &offer.version.to_string()),
                    body,
                    Some(action),
                )
            }
            State::Installing => (
                "update.tagUpdate",
                tr("gpui.installing").into(),
                tr("gpui.authorize").into(),
                None,
            ),
            State::InstallStopped(offer, _, reason) => (
                "update.tagUpdate",
                versioned("update.readyTitle", &offer.version.to_string()),
                tr(reason).into(),
                Some("gpui.install"),
            ),
            State::Installed(offer, failed) => (
                "update.tagUpdate",
                versioned("gpui.installed", &offer.version.to_string()),
                tr(if *failed {
                    "gpui.restartFailed"
                } else {
                    "gpui.restartBody"
                })
                .into(),
                Some("gpui.restartApp"),
            ),
            State::Restarting => (
                "update.tagUpdate",
                tr("gpui.restarting").into(),
                String::new(),
                None,
            ),
            State::Opening => (
                "update.tagUpdate",
                tr("gpui.opening").into(),
                String::new(),
                None,
            ),
            State::Failed(reason) => (
                "update.failed",
                tr("update.failed").into(),
                tr(reason).into(),
                Some("update.retry"),
            ),
            State::Idle | State::Quit => unreachable!(),
        };
        Panel {
            tag: tr(tag),
            title,
            body,
            action: action.map(tr),
        }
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
            || matches!(self.updater.state, State::Installed(..))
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
            || matches!(self.updater.state, State::Installed(..))
            || (!shown
                && matches!(
                    self.updater.state,
                    State::Available(_)
                        | State::Ready(..)
                        | State::InstallStopped(..)
                        | State::Failed(_)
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
        self.updater.selected = match self.updater.state {
            State::Available(_) | State::Ready(..) | State::InstallStopped(..) => Choice::Primary,
            _ => Choice::Close,
        };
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
                    Err(_) => State::Failed("gpui.checkFailed"),
                }
            });
        } else {
            self.updater.state = State::Off("gpui.noUpdateKey");
        }
    }

    pub(crate) fn update_action(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if choice == Choice::Close {
            self.close_info();
            cx.notify();
            return;
        }
        let manual = choice == Choice::Folder;
        if manual && !self.updater.manual() {
            return;
        }
        match &self.updater.state {
            State::Available(offer) => self.download_update(offer.clone(), false, cx),
            State::Installed(offer, _) => {
                let offer = offer.clone();
                let test_socket = self.mode == crate::launch::Mode::Test;
                self.update_job(State::Restarting, cx, move || {
                    if offer.restart(test_socket).is_ok() {
                        State::Quit
                    } else {
                        State::Installed(offer, true)
                    }
                });
            }
            State::Ready(offer, path) | State::InstallStopped(offer, path, _)
                if offer.package.native() && !manual =>
            {
                let (offer, path) = (offer.clone(), path.clone());
                self.update_job(State::Installing, cx, move || match offer.install(&path) {
                    Install::Installed => State::Installed(offer, false),
                    Install::Cancelled => State::InstallStopped(offer, path, "gpui.cancelled"),
                    Install::Authorization => State::InstallStopped(offer, path, "gpui.authFailed"),
                    Install::Failed => State::InstallStopped(offer, path, "gpui.installFailed"),
                    Install::Invalid => State::Failed("gpui.invalidPackage"),
                    Install::Unconfirmed => State::Failed("gpui.unconfirmed"),
                });
            }
            State::Ready(offer, path) | State::InstallStopped(offer, path, _) => {
                let (offer, path) = (offer.clone(), path.clone());
                self.update_job(State::Opening, cx, move || {
                    if offer.open(&path).is_ok() {
                        State::Idle
                    } else {
                        State::Failed("gpui.openFailed")
                    }
                });
            }
            State::Failed(_) => self.check_for_updates(cx),
            _ => {}
        }
        cx.notify();
    }

    fn download_update(&mut self, offer: Offer, automatic: bool, cx: &mut Context<Self>) {
        self.update_job(
            State::Downloading(offer.version.to_string()),
            cx,
            move || {
                let result = if automatic {
                    offer.automatic_download()
                } else {
                    offer.download()
                };
                match result {
                    Ok(path) => State::Ready(offer, path),
                    Err(_) if automatic => State::Available(offer),
                    Err(_) => State::Failed("gpui.downloadFailed"),
                }
            },
        );
    }

    fn update_job(
        &mut self,
        state: State,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> State + Send + 'static,
    ) {
        self.updater.state = state;
        self.updater.selected = Choice::Close;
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
                        this.download_update(offer, true, cx);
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
