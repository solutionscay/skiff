//! Desktop notifications. A screen owns its wait, so removing the
//! session or replacing its Host also drops the notification.
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos::Shown;

#[cfg(not(target_os = "macos"))]
type Shown = mpsc::Sender<()>;
#[cfg(not(target_os = "macos"))]
use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc,
};

use gpui::{Context, Window};
use skiff_core::session::SessionState;

use crate::{Keys, Workspace, i18n};

const SETTLE: Duration = Duration::from_millis(250);
const SAME_WAIT: Duration = Duration::from_secs(2);

pub(crate) struct Wait {
    started: Instant,
    left: Option<Instant>,
    shown: Option<Shown>,
}

pub(crate) struct Target {
    overdue: bool,
    route: u64,
    id: String,
    started: Instant,
}

impl Workspace {
    pub(crate) fn listen_notifications(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> async_channel::Sender<Target> {
        let (tx, rx) = async_channel::unbounded::<Target>();
        #[cfg(target_os = "macos")]
        macos::install();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(target) = rx.recv().await {
                if this
                    .update_in(cx, |view, window, cx| {
                        let Target { route, id, started, overdue } = target;
                        let live = view.with_host(route, |v| {
                            !v.hosts.down
                                && v.find(&id)
                                    .and_then(|i| if overdue { v.screens[i].watch_alert.as_ref() } else { v.screens[i].wait.as_ref() })
                                    .is_some_and(|w| w.started == started && w.shown.is_some())
                        });
                        if live != Some(true) {
                            return;
                        }
                        if view.settings.is_some() {
                            view.close_settings(window, cx);
                        }
                        view.close_mission(None, false);
                        view.close_preview();
                        if view.focus_route(route) {
                            view.hosts.folded.remove(&view.hosts.shown);
                            view.show_session(&id);
                            view.keys = Keys::Terminal;
                            #[cfg(target_os = "macos")]
                            cx.activate(true);
                            window.activate_window();
                            window.focus(&view.focus, cx);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        tx
    }

    pub(crate) fn notification_seen(&self, id: &str) -> bool {
        self.foreground
            && !self.hosts.background
            && !self.hosts.down
            && self.active.as_deref() == Some(id)
            && !self.peek_on()
            && self.settings.is_none()
            && !self.mission.open
            && !(self.keys == Keys::Tree
                && self
                    .current
                    .as_deref()
                    .is_some_and(|r| r.starts_with("group:")))
    }

    pub(crate) fn wait_moved(&mut self, id: &str, state: SessionState, cx: &mut Context<Self>) {
        let Some(i) = self.find(id) else { return }; // Excludes peek tools.
        let now = Instant::now();
        let wait = &mut self.screens[i].wait;
        if state != SessionState::Waiting {
            if let Some(w) = wait {
                w.left.get_or_insert(now);
            }
            return;
        }
        if let Some(w) = wait
            && w.left
                .is_none_or(|left| now.duration_since(left) < SAME_WAIT)
        {
            w.left = None;
            return;
        }
        *wait = Some(Wait {
            started: now,
            left: None,
            shown: None,
        });
        if self.notification_seen(id) {
            return;
        }
        let target = Target {
            overdue: false,
            route: self.hosts.generation,
            id: id.to_owned(),
            started: now,
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |v, _| {
                v.with_host(target.route, |v| v.notify_wait(target));
            });
        })
        .detach();
    }

    fn notify_wait(&mut self, target: Target) {
        if self.hosts.down || self.notification_seen(&target.id) {
            return;
        }
        let Some(i) = self.find(&target.id) else {
            return;
        };
        let screen = &self.screens[i];
        let s = &screen.info;
        if s.state != SessionState::Waiting
            || !screen
                .wait
                .as_ref()
                .is_some_and(|w| w.started == target.started)
        {
            return;
        }
        let body = s
            .program_status
            .as_ref()
            .filter(|p| p.state == "blocked")
            .and_then(|p| p.msg.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| i18n::tr("notify.waiting"))
            .to_owned();
        self.show_notification(i, target, body);
    }

    pub(crate) fn watch_moved(&mut self, id: &str) {
        let Some(i) = self.find(id) else { return };
        let screen = &mut self.screens[i];
        let item = screen.info.watch.as_ref().and_then(|w| w.overdue.as_ref());
        let Some((key, count)) = item.and_then(|o| o.alert.as_ref().map(|key| (key, o.count)))
            .filter(|_| screen.info.state != SessionState::Done) else {
            screen.watch_alert = None;
            return;
        };
        // A registration can come back, or a newer notice can clear first.
        if key <= &screen.watch_key {
            return;
        }
        screen.watch_key.clone_from(key);
        screen.watch_alert = None;
        if self.hosts.down || self.notification_seen(id) {
            return;
        }
        let started = Instant::now();
        self.screens[i].watch_alert = Some(Wait { started, left: None, shown: None });
        let target = Target { route: self.hosts.generation, id: id.to_owned(), started, overdue: true };
        self.show_notification(i, target, i18n::tn("notify.overdue", count as usize, &[]));
    }

    fn show_notification(&mut self, i: usize, target: Target, body: String) {
        let overdue = target.overdue;
        let s = &self.screens[i].info;
        let name = self.task_title(s);
        let clicks = self.notification_clicks.clone();
        let place = self.session_place(s);
        let title = match place {
            Some(p) => i18n::fill(
                i18n::tr("notify.title"),
                &[("name", &name), ("project", &self.projects[p.project].name)],
            ),
            None => name.clone(),
        };
        #[cfg(target_os = "macos")]
        let shown = {
            let dir = crate::base_name(&s.cwd);
            let subtitle = match place {
                Some(p) => {
                    let project = &self.projects[p.project];
                    let tree = &project.worktrees[p.worktree];
                    if (tree.is_main && tree.path == s.cwd) || dir.is_empty() {
                        project.name.clone()
                    } else {
                        i18n::fill(
                            i18n::tr("notify.subtitle"),
                            &[("project", &project.name), ("dir", &dir)],
                        )
                    }
                }
                None => dir,
            };
            let request = format!(
                "{}-{}",
                if overdue { "watch" } else { "session" },
                serde_json::json!([self.hosts.shown, target.id])
            );
            macos::show(request, &name, &subtitle, &body, &title, target, clicks)
        };
        #[cfg(not(target_os = "macos"))]
        let shown = {
            let (shown, cancel) = mpsc::channel();
            std::thread::Builder::new()
                .name("skiff-notify".into())
                .spawn(move || {
                    if show(&title, &body, cancel) {
                        let _ = clicks.try_send(target);
                    }
                })
                .ok()
                .map(|_| shown)
        };
        let screen = &mut self.screens[i];
        let slot = if overdue { &mut screen.watch_alert } else { &mut screen.wait };
        if let Some(wait) = slot {
            wait.shown = shown;
        }
    }
}

// notify-send prints the server ID first, then the action when the user
// clicks. Keep the child off the UI thread and reap it even on cancellation.
#[cfg(not(target_os = "macos"))]
fn show(title: &str, body: &str, cancel: mpsc::Receiver<()>) -> bool {
    let body = body
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let Ok(mut child) = Command::new("notify-send")
        .args([
            "-a",
            "Skiff",
            "-i",
            "skiff-gpui",
            "-p",
            "-A",
            "default=Skiff",
            "--",
            title,
            &body,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
    else {
        return false;
    };
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let id = lines
        .next()
        .and_then(Result::ok)
        .and_then(|s| s.parse::<u32>().ok());
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return status.success()
                    && lines.next().and_then(Result::ok).as_deref() == Some("default");
            }
            Ok(None)
                if id.is_some()
                    && matches!(
                        cancel.recv_timeout(Duration::from_millis(100)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) =>
            {
                continue;
            }
            _ => break,
        }
    }
    if let Some(id) = id {
        let _ = Command::new("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.Notifications",
                "--object-path",
                "/org/freedesktop/Notifications",
                "--method",
                "org.freedesktop.Notifications.CloseNotification",
                &id.to_string(),
            ])
            .stdout(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

impl crate::Screen {
    pub(crate) fn dismiss_notification(&mut self) {
        for wait in [&mut self.wait, &mut self.watch_alert].into_iter().flatten() {
            wait.shown = None;
        }
    }
}
