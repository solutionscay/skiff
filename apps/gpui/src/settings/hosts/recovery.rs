//! Check list actions and their confirmations, following appearance/hostFixes.ts.
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px, rgb,
};
use skiff_client::host::{check::Fix, keys::Fingerprint};
use skiff_core::VERSION;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::{
    Workspace,
    hosts::{
        Check, Page,
        recovery::{self, Done, Log, Request, RowResult},
    },
    i18n::{fill, tn, tr},
    prompt::{Ask, Prompt},
    settings::Tab,
    ui::{Act, Confirm},
};

const INSTALL: &str = "set.hosts.install";
const UPDATE: &str = "set.hosts.apply";
const END: &str = "set.hosts.end";
const TRUST: &str = "set.hosts.trust";
const REVIEW: &str = "set.hosts.review";
const REPLACE: &str = "set.hosts.replace";
const MAKE: &str = "set.hosts.make";
const LINGER: &str = "set.hosts.linger";
const RUN: &str = "set.hosts.running";
const RETRY: &str = "set.hosts.retry";

pub(super) fn label(f: Fix) -> &'static str {
    tr(match f {
        Fix::InstallSkiff => "hosts.fix.installSkiff",
        Fix::UpdateSkiff => "hosts.updateSkiff",
        Fix::StartSkiff => "hosts.fix.start",
        Fix::TurnOnLinger => "hosts.fix.linger",
        Fix::TrustKey => "hosts.fix.trustKey",
        Fix::ReviewKey => "hosts.fix.reviewKey",
        Fix::MakeKey => "hosts.fix.makeKey",
        Fix::UnlockKey => "hosts.fix.unlockKey",
        Fix::InstallKey => "hosts.fix.installKey",
        Fix::FixPermissions => "hosts.fix.permissions",
        Fix::CopyPublicKey => "hosts.fix.showKey",
    })
}

fn ask(n: u64, key: &str, title: String, body: String, action: &str) -> Confirm {
    Confirm {
        title,
        body,
        action: action.into(),
        act: Act::Pick(key.into(), n.to_string()),
    }
}

fn prints(title: &str, fs: &[Fingerprint]) -> String {
    let mut out = format!("\n{title}");
    for f in fs {
        out.push_str(&format!("\n{}  {}", f.kind, f.sha256));
    }
    out
}

impl Workspace {
    fn checked_host(&self, n: u64) -> Option<&Check> {
        let Page::Check(c) = &self.hosts.page else {
            return None;
        };
        (c.n == n
            && self.settings.as_ref()?.tab == Tab::Hosts
            && self.hosts.find(&c.id)? == c.recovery.host.as_ref()?)
        .then_some(c)
    }

    pub(super) fn host_fix(&mut self, n: u64, f: Fix, cx: &mut Context<Self>) {
        let Some(c) = self.checked_host(n) else {
            return;
        };
        let Some(r) = &c.report else { return };
        let h = c.recovery.host.as_ref().unwrap();
        if c.recovery.busy.is_some()
            || self.confirm.is_some()
            || self.prompt.is_some()
            || !recovery::offered(h, r, f, c.recovery.reinstall)
        {
            return;
        }
        let msg = |k| fill(tr(k), &[("name", &h.name), ("version", VERSION)]);
        let (key, title, body, action) = match f {
            Fix::InstallSkiff => (
                INSTALL,
                "hosts.install.title",
                if r.platform.as_ref().is_some_and(|p| p.0 == "macos") {
                    "hosts.install.bodyMac"
                } else {
                    "hosts.install.body"
                },
                "hosts.install.action",
            ),
            Fix::UpdateSkiff => (
                UPDATE,
                "hosts.update.title",
                if c.recovery.reinstall || r.other_build {
                    "hosts.update.bodyBuild"
                } else {
                    "hosts.update.body"
                },
                "hosts.update.action",
            ),
            Fix::TurnOnLinger => (
                LINGER,
                "hosts.linger.title",
                "hosts.linger.body",
                "hosts.linger.action",
            ),
            Fix::MakeKey => (
                MAKE,
                "hosts.make.title",
                "hosts.make.body",
                "hosts.make.action",
            ),
            Fix::UnlockKey | Fix::InstallKey | Fix::FixPermissions => {
                let user = h
                    .user
                    .as_deref()
                    .or_else(|| h.destination.split_once('@').map(|(u, _)| u))
                    .unwrap_or("");
                let who = fill(
                    tr(if user.is_empty() {
                        "hosts.secret.yours"
                    } else {
                        "hosts.secret.who"
                    }),
                    &[("user", user), ("name", &h.name)],
                );
                let (title, body, action) = match f {
                    Fix::UnlockKey => (
                        "hosts.secret.unlockTitle",
                        "hosts.secret.unlockBody",
                        "hosts.secret.unlockAction",
                    ),
                    Fix::FixPermissions => (
                        "hosts.secret.fixTitle",
                        "hosts.secret.fixBody",
                        "hosts.secret.fixAction",
                    ),
                    _ => (
                        "hosts.secret.installTitle",
                        "hosts.secret.installBody",
                        "hosts.secret.installAction",
                    ),
                };
                self.open_prompt(Prompt {
                    ask: Ask::HostSecret(n, f),
                    title: msg(title),
                    body: fill(tr(body), &[("who", &who), ("name", &h.name)]),
                    placeholder: tr(if f == Fix::UnlockKey {
                        "hosts.secret.passphrase"
                    } else {
                        "hosts.secret.password"
                    })
                    .into(),
                    action: tr(action).into(),
                    ..Default::default()
                });
                return cx.notify();
            }
            _ => return self.run_host_fix(n, f, String::new(), None, cx),
        };
        self.confirm = Some(ask(n, key, msg(title), msg(body), tr(action)));
        cx.notify();
    }

    pub(super) fn host_confirmed(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let Ok(n) = value.parse() else { return };
        let Some(c) = self.checked_host(n) else {
            return;
        };
        let f = match key {
            INSTALL => Fix::InstallSkiff,
            UPDATE | END => Fix::UpdateSkiff,
            LINGER => Fix::TurnOnLinger,
            MAKE => Fix::MakeKey,
            RETRY => {
                if let Some(f) = c.recovery.result.as_ref().and_then(|r| r.retry) {
                    self.host_fix(n, f, cx);
                }
                return;
            }
            REVIEW | TRUST | REPLACE => {
                let Some(s) = &c.recovery.scan else { return };
                if key == REVIEW {
                    let file = dirs::home_dir()
                        .and_then(|home| s.file.strip_prefix(home).ok())
                        .map(|p| format!("~/{}", p.display()))
                        .unwrap_or_else(|| s.file.display().to_string());
                    self.confirm = Some(ask(
                        n,
                        REPLACE,
                        fill(
                            tr("hosts.replace.title"),
                            &[("name", &self.host_label(Some(&c.id)))],
                        ),
                        fill(tr("hosts.replace.body"), &[("file", &file)]),
                        tr("hosts.replace.action"),
                    ));
                    return;
                }
                if (key == REPLACE) != !s.known.is_empty() {
                    return;
                }
                if c.report
                    .as_ref()
                    .is_some_and(|r| r.rows.iter().any(|l| l.fix == Some(Fix::ReviewKey)))
                {
                    Fix::ReviewKey
                } else {
                    Fix::TrustKey
                }
            }
            _ => return,
        };
        self.run_host_fix(n, f, String::new(), Some(key), cx);
    }

    pub(crate) fn submit_host_secret(
        &mut self,
        n: u64,
        f: Fix,
        secret: String,
        cx: &mut Context<Self>,
    ) {
        if matches!(f, Fix::UnlockKey | Fix::InstallKey | Fix::FixPermissions) && !secret.is_empty()
        {
            self.run_host_fix(n, f, secret, None, cx);
        }
    }

    fn run_host_fix(
        &mut self,
        n: u64,
        f: Fix,
        secret: String,
        confirmation: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(c) = self.checked_host(n) else {
            return;
        };
        let end = confirmation == Some(END);
        // Neither a row press nor a retry can authorize a server change by itself.
        match f {
            Fix::InstallSkiff if confirmation != Some(INSTALL) => return,
            Fix::UpdateSkiff if !matches!(confirmation, Some(UPDATE | END)) => return,
            Fix::TurnOnLinger if confirmation != Some(LINGER) => return,
            Fix::MakeKey if confirmation != Some(MAKE) => return,
            _ => {}
        }
        if c.recovery.busy.is_some() || (end && c.recovery.ending.is_none()) {
            return;
        }
        let Some(checked) = c.report.clone() else {
            return;
        };
        let h = c.recovery.host.clone().unwrap();
        let Ok(input) = recovery::input(&h, &self.hosts.memo(&h.id)) else {
            return;
        };
        let (file, options) = (self.hosts.file(), self.hosts.options());
        let Page::Check(c) = &mut self.hosts.page else {
            return;
        };
        let a = &mut c.recovery;
        // A fresh row click only scans, even if the last dialog was dismissed.
        let scan = a
            .scan
            .take()
            .filter(|_| matches!(confirmation, Some(TRUST | REPLACE)));
        let req = Request {
            h: h.clone(),
            file,
            options,
            input,
            checked,
            fix: f,
            reinstall: a.reinstall,
            ending: a.ending.take().filter(|_| end),
            scan,
            secret,
        };
        c.error = None;
        a.busy = Some(f);
        let installing = matches!(f, Fix::InstallSkiff | Fix::UpdateSkiff);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let log = Arc::new(Mutex::new(Log::new(tx)));
        a.log = None;
        if installing {
            a.result = None;
            a.log = Some(log.clone());
            let install = f == Fix::InstallSkiff;
            let title = fill(
                tr(if install {
                    "hosts.install.running"
                } else {
                    "hosts.update.running"
                }),
                &[("name", &h.name)],
            );
            self.confirm = Some(ask(
                n,
                RUN,
                title,
                String::new(),
                tr(if install {
                    "hosts.install.working"
                } else {
                    "hosts.update.working"
                }),
            ));
        }
        let task = self.rt.spawn(async move {
            let step = |event| log.lock().unwrap().push(event);
            tokio::select! {
                biased;
                _=rx=>None,
                r=req.run(&step)=>Some(r)
            }
        });
        cx.spawn(async move |this, cx| {
            while installing && !task.is_finished() {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
            let result = task.await.unwrap_or_else(|e| Some(Err(e.to_string())));
            let _ = this.update(cx, |this, cx| {
                this.host_fix_done(n, f, result, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn host_fix_done(
        &mut self,
        n: u64,
        f: Fix,
        result: Option<Result<Done, String>>,
        cx: &mut Context<Self>,
    ) {
        let Page::Check(c) = &mut self.hosts.page else {
            return;
        };
        if c.n != n || c.recovery.busy != Some(f) {
            return;
        }
        let id = c.id.clone();
        let a = &mut c.recovery;
        a.busy = None;
        let Some(h) = a.host.clone() else { return };
        let name = h.name.as_str();
        let modal = matches!(
            self.confirm.as_ref().map(|c| &c.act),
            Some(Act::Pick(k, v)) if k == RUN && *v == n.to_string()
        );
        if modal {
            self.confirm = None;
        }
        let visible = self.settings.as_ref().is_some_and(|s| s.tab == Tab::Hosts)
            && self.confirm.is_none()
            && self.prompt.is_none()
            && self.hosts.known.contains(&h);
        let Some(result) = result else {
            a.log = None;
            return;
        };
        let msg = |k| fill(tr(k), &[("name", name)]);
        let mut row = None;
        let made_key = matches!(&result, Ok(Done::MadeKey));
        match result {
            Err(e) => {
                if let Some(log) = &a.log {
                    let mut log = log.lock().unwrap();
                    let output = format!("{}\n{e}", log.lines.join("\n"));
                    log.stop = None;
                    a.result = Some(RowResult {
                        text: e.clone(),
                        output,
                        retry: Some(f),
                    });
                    if visible && modal {
                        let title = msg(if f == Fix::InstallSkiff {
                            "hosts.install.failed"
                        } else {
                            "hosts.update.failed"
                        });
                        self.confirm = Some(ask(n, RETRY, title, e, tr("hosts.tryAgain")));
                    }
                } else {
                    c.error = Some(e);
                }
                return;
            }
            Ok(Done::Scan(s)) => {
                if !visible {
                    return;
                }
                let (key, title, body, action) = if s.known.is_empty() {
                    (
                        TRUST,
                        msg("hosts.trust.title"),
                        msg("hosts.trust.body") + &prints(tr("hosts.trust.print"), &s.fingerprints),
                        tr("hosts.trust.action"),
                    )
                } else {
                    (
                        REVIEW,
                        msg("hosts.changed.title"),
                        msg("hosts.changed.body")
                            + &prints(tr("hosts.changed.known"), &s.known)
                            + &prints(tr("hosts.changed.now"), &s.fingerprints),
                        tr("hosts.changed.action"),
                    )
                };
                a.scan = Some(s);
                self.confirm = Some(ask(n, key, title, body, action));
                return;
            }
            Ok(Done::End(from, sessions)) => {
                a.log = None;
                if !visible || !modal {
                    return;
                }
                let count = sessions.len();
                let title = tn("hosts.update.endTitle", count, &[("name", name)]);
                let body = fill(
                    tr("hosts.update.endBody"),
                    &[("version", &from), ("names", &sessions.join(", "))],
                );
                a.ending = Some((from, sessions));
                self.confirm = Some(ask(
                    n,
                    END,
                    title,
                    body,
                    &tn("hosts.update.endAction", count, &[]),
                ));
                return;
            }
            Ok(Done::Installed(text, refused)) => {
                if let Some(log) = a.log.take() {
                    let log = log.lock().unwrap();
                    row = Some(RowResult {
                        text: format!("{text}  {:.0} s", log.start.elapsed().as_secs_f32()),
                        output: log.lines.join("\n"),
                        retry: None,
                    });
                }
                self.host_note(&id, |m| m.linger_refused = refused);
            }
            Ok(Done::Reveal(path)) => {
                cx.reveal_path(&path);
                return;
            }
            Ok(Done::Linger(refused)) => self.host_note(&id, |m| m.linger_refused = refused),
            Ok(Done::Key(key)) => self.host_note(&id, |m| m.key = key),
            Ok(Done::MadeKey) => {}
        }
        if visible {
            self.host_run_check(id, made_key.then_some(Fix::InstallKey), false, row, cx);
        }
    }
}

impl Workspace {
    pub(crate) fn host_dialog(&self, act: &Act) -> recovery::Dialog {
        let mut ui = recovery::Dialog::default();
        let Act::Pick(key, value) = act else {
            return ui;
        };
        ui.go = matches!(
            key.as_str(),
            INSTALL | UPDATE | MAKE | LINGER | TRUST | RUN | RETRY
        );
        if !matches!(key.as_str(), RUN | RETRY) {
            return ui;
        }
        let Page::Check(c) = &self.hosts.page else {
            return ui;
        };
        if value != &c.n.to_string() {
            return ui;
        }
        let Some(log) = &c.recovery.log else {
            return ui;
        };
        let log = log.lock().unwrap();
        let t = self.tokens;
        ui.running = key == RUN;
        ui.locked = ui.running && (log.step >= 5 || log.stop.is_none());
        ui.output = c.recovery.result.as_ref().map(|r| r.output.clone());
        let steps = skiff_client::host::install::STEPS;
        let step = log.step.min(steps);
        ui.count = Some(format!(
            "{step} / {steps} · {} s",
            log.start.elapsed().as_secs()
        ));
        let line = |time: String, text: String, ink: u32, now: bool| {
            div()
                .h(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .text_color(rgb(ink))
                .child(
                    div()
                        .w(px(40.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .children(now.then(|| {
                            div()
                                .size(px(8.))
                                .bg(rgb(if ui.running { t.working } else { t.error }))
                        })),
                )
                .child(
                    div()
                        .w(px(56.))
                        .flex_none()
                        .text_color(rgb(t.text_dim))
                        .child(time),
                )
                .child(div().flex_1().min_w_0().truncate().pr(px(16.)).child(text))
        };
        let scroll = crate::prompt::scroll("host-progress");
        if ui.running {
            scroll.scroll_to_bottom();
        }
        let mut lines = div()
            .id("host-progress")
            .track_scroll(&scroll)
            .max_h(px(260.))
            .overflow_y_scroll()
            .bg(rgb(t.bg_deep))
            .py(px(4.))
            .font_family("JetBrains Mono")
            .text_size(px(12.));
        for (i, entry) in log.lines.iter().enumerate() {
            let last = i + 1 == log.lines.len();
            let (time, text) = entry.split_once("  ").unwrap_or(("", entry));
            let ink = if !last {
                t.text_3
            } else if ui.running {
                t.text
            } else {
                t.error_text
            };
            lines = lines.child(line(time.into(), text.into(), ink, last));
        }
        if ui.running {
            let last = if c.recovery.busy == Some(Fix::InstallSkiff) {
                "hosts.step.startBoth"
            } else {
                "hosts.step.startHost"
            };
            let pending = [
                "hosts.checkTitle",
                "hosts.step.get",
                "hosts.step.upload",
                "hosts.step.unpack",
                "hosts.step.switch",
                last,
            ];
            for k in pending.into_iter().skip(step as usize) {
                let text = fill(
                    tr(k),
                    &[
                        ("version", VERSION),
                        ("name", &self.host_label(Some(&c.id))),
                    ],
                );
                lines = lines.child(line(String::new(), text, t.text_dim, false));
            }
        }
        ui.progress = Some(
            div()
                .min_h_0()
                .flex()
                .flex_col()
                .child(self.progress_bar(
                    "host-install-progress",
                    self.confirm.as_ref().map_or_else(
                        || self.host_label(Some(&c.id)),
                        |dialog| dialog.title.clone(),
                    ),
                    100. * step as f32 / steps as f32,
                    if ui.running { t.working } else { t.error },
                ))
                .child(
                    div()
                        .relative()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(lines)
                        .child(self.overlay_scrollbar(&scroll)),
                )
                .into_any_element(),
        );
        ui
    }

    pub(crate) fn host_running(&self) -> bool {
        matches!(self.confirm.as_ref().map(|c| &c.act), Some(Act::Pick(k, _)) if k == RUN)
    }

    pub(crate) fn host_cancel_run(&mut self) {
        if let Page::Check(c) = &self.hosts.page
            && let Some(log) = &c.recovery.log
        {
            let mut log = log.lock().unwrap();
            if log.step < 5
                && let Some(stop) = log.stop.take()
            {
                let _ = stop.send(());
            }
        }
    }
}
