//! Manual GPUI updates belong to the local window, independent of the active Host.
mod linux;

use std::path::PathBuf;

use gpui::{AppContext, Context};

use crate::{
    Workspace,
    i18n::{fill, tr},
    menubar::Info,
};
use linux::{Offer, Package};

#[derive(Default)]
pub(crate) struct Updater {
    state: State,
    pub action_selected: bool,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Off(&'static str),
    Checking,
    Current,
    Available(Offer),
    Downloading(String),
    Ready(Offer, PathBuf),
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
    pub fn dismiss(&mut self) {
        if !self.busy() {
            *self = Self::default();
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.state,
            State::Checking | State::Downloading(_) | State::Opening
        )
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
            State::Checking => (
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
                let instructions = match offer.package {
                    Package::Deb | Package::Rpm => "gpui.openPackage",
                    Package::AppImage => "gpui.runImage",
                    Package::Archive => "gpui.extractArchive",
                };
                (
                    "update.tagUpdate",
                    versioned("update.readyTitle", &offer.version.to_string()),
                    fill(tr(instructions), &[("path", &path.display().to_string())]),
                    Some(if offer.package.native() {
                        "gpui.openInstaller"
                    } else {
                        "menu.showInFileManager"
                    }),
                )
            }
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
            State::Idle => unreachable!(),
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
    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        let reopen = self.info != Some(Info::Updates)
            && matches!(
                self.updater.state,
                State::Ready(..) | State::Available(_) | State::Failed(_)
            );
        self.open_info(Info::Updates);
        self.updater.action_selected = false;
        if reopen || self.updater.busy() {
            return;
        }
        if cfg!(any(test, debug_assertions)) {
            self.updater.state = State::Off("gpui.development");
        } else if !cfg!(target_arch = "x86_64") {
            self.updater.state = State::Off("gpui.unsupportedPackage");
        } else if let Some(key) = option_env!("SPARKLE_PUBLIC_KEY").filter(|k| !k.trim().is_empty())
        {
            self.update_job(State::Checking, cx, move || {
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

    pub fn update_action(&mut self, cx: &mut Context<Self>) {
        match &self.updater.state {
            State::Available(offer) => {
                let offer = offer.clone();
                self.update_job(
                    State::Downloading(offer.version.to_string()),
                    cx,
                    move || match offer.download() {
                        Ok(path) => State::Ready(offer, path),
                        Err(_) => State::Failed("gpui.downloadFailed"),
                    },
                );
            }
            State::Ready(offer, path) => {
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

    fn update_job(
        &mut self,
        state: State,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> State + Send + 'static,
    ) {
        self.updater.state = state;
        self.updater.action_selected = false;
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let state = task.await;
            let _ = this.update(cx, |this, cx| {
                this.updater.state = state;
                if matches!(this.updater.state, State::Idle) && this.info == Some(Info::Updates) {
                    this.close_info();
                }
                cx.notify();
            });
        })
        .detach();
    }
}
