//! The warning belongs to the shown connection. Only a user request can
//! arm a restart. Never carry it over to a replacement connection.
use crate::{daemon::reload::{self, Offer}, i18n};
use std::time::Duration;

use gpui::{Anchor, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Styled, Window, base::{Button, Popup}, div, px, rgb};
use skiff_core::{VERSION, session::{SessionInfo, SessionState}};

use super::Page;
use crate::{Workspace, i18n::{current, fill, tn, tr}, project::branch_name,
    ui::{Act, Confirm}, worktrees};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Reload, Unavailable, Outdated, Protocol, Newer, Hung, Failed, Remote, Identity, Update,
}

impl Kind {
    fn words(self) -> (&'static str, &'static str) {
        let (label, title) = match self {
            Self::Reload | Self::Unavailable => ("daemon.badgeUpdate", "daemon.titleOutdated"),
            Self::Outdated => ("daemon.badgeOutdated", "daemon.titleOutdated"),
            Self::Protocol => ("daemon.badgeProtocol", "daemon.titleProtocol"),
            Self::Newer => ("daemon.badgeNewer", "daemon.titleNewer"),
            Self::Hung => ("daemon.badgeHung", "daemon.titleHung"),
            Self::Failed => ("daemon.badgeFailed", "daemon.titleFailed"),
            Self::Remote => ("daemon.badgeRemote", "daemon.titleRemote"),
            Self::Identity => ("daemon.badgeIdentity", "daemon.titleIdentity"),
            Self::Update => ("daemon.badgeUpdate", "daemon.titleUpdate"),
        };
        (tr(label), tr(title))
    }
}

#[derive(Default)]
pub(crate) struct State {
    panel: Option<(u64, Kind)>,
    action: bool,
    pub(super) idle: Option<u64>,
    running: Option<u64>,
    pub(super) reconnect_error: Option<String>,
    failure: Option<(u64, Kind, String)>,
    /// The bundled version this app last reloaded onto by itself, once each.
    auto: Option<String>,
    /// The automatic reload onto this version is running.
    updating: bool,
    /// The automatic reload onto this version failed: the badge offers it again.
    auto_failed: Option<String>,
    /// The bundled skiffd's change time, to find an update made in place.
    bundle: Option<std::time::SystemTime>,
}

impl Workspace {
    fn live_sessions(&self) -> impl Iterator<Item = &SessionInfo> {
        self.screens.iter().map(|s| &s.info).filter(|s| s.state != SessionState::Done)
    }

    pub(crate) fn daemon_working(&self) -> usize {
        self.live_sessions().filter(|s| s.state == SessionState::Working).count()
    }

    pub(crate) fn daemon_label(&self) -> String {
        let mut label = if self.remote() { format!("{} · ", self.shown_host_name()) } else { String::new() };
        if self.hosts.restart.updating && !self.remote() {
            label.push_str(tr("daemon.updating"));
        } else if self.connection.hung && !self.hosts.down {
            label.push_str(tr("daemon.badgeHung"));
        } else if self.hosts.down {
            label.push_str(tr(if self.remote() { "daemon.disconnected" } else { "daemon.unreachable" }));
        } else {
            label.push_str(&fill(tr(if self.started { "daemon.started" } else { "daemon.version" }),
                &[("version", &self.connection.version)]));
        }
        label
    }

    fn daemon_warning(&self) -> Option<(Kind, String)> {
        let route = self.hosts.generation;
        let state = &self.hosts.restart;
        if state.running == Some(route) { return None; }
        let v = &self.connection.version;
        if let Some(id) = self.hosts.shown.as_deref() {
            if self.hosts.down {
                let attempt = self.hosts.attempt_to(Some(id))?;
                if attempt.phase != super::Phase::Failed { return None; }
                let kind = if attempt.received.is_some() && attempt.tried.as_ref() == self.hosts.find(id) {
                    Kind::Identity
                } else { Kind::Remote };
                return Some((kind, attempt.lines.last()?.clone()));
            }
            let memo = self.hosts.memo(id);
            let version = memo.skiff.as_ref().unwrap_or(v);
            if skiff_client::host::check::newer(version, VERSION) {
                let name = self.shown_host_name();
                return Some((Kind::Remote, i18n::fill(i18n::tr("gpui.remoteNewer"), &[("name", &name.to_string()), ("version", &version.to_string()), ("VERSION", &VERSION.to_string())])));
            }
            return memo.update.then(|| (Kind::Update, i18n::fill(i18n::tr("gpui.remoteUpdate"), &[("version", &version.to_string()), ("VERSION", &VERSION.to_string())])));
        }
        if let Some((generation, kind, message)) = &state.failure && *generation == route {
            return Some((*kind, message.clone()));
        }
        if self.hosts.down { return None; }
        if self.connection.hung {
            return Some((Kind::Hung, i18n::tr("gpui.hung").into()));
        }
        // The app reloads by itself: a badge only when that failed.
        if let Offer::Reload(to) = &self.connection.update_offer {
            return (state.auto_failed.as_ref() == Some(to)).then(|| (Kind::Reload,
                fill(tr("daemon.reloadBody"), &[("v", v), ("VERSION", to)])));
        }
        let order = skiff_core::compare_versions(v, VERSION);
        if !skiff_core::compatible_protocol(self.connection.protocol) {
            let n = self.live_sessions().count();
            let running = i18n::fill(i18n::local(
                if n == 1 { "{count} session is running" } else { "{count} sessions are running" },
                if n == 1 { "Hay {count} sesión activa" } else { "Hay {count} sesiones activas" },
                "有 {count} 个会话正在运行",
            ), &[("count", &n.to_string())]);
            return Some((Kind::Protocol, i18n::fill(i18n::tr("gpui.protocol"), &[("v", &v.to_string()), ("VERSION", &VERSION.to_string()), ("running", &running.to_string())])));
        }
        if order.is_gt() {
            return Some((Kind::Newer, i18n::fill(i18n::tr("gpui.newerDaemon"), &[("v", &v.to_string()), ("VERSION", &VERSION.to_string())])));
        }
        match &self.connection.update_offer {
            Offer::None => return None,
            Offer::Reload(_) => return None,
            Offer::Unavailable(error) => return Some((Kind::Unavailable, error.clone())),
            Offer::Restart => {}
        }
        order.is_lt().then(|| {
            let n = self.live_sessions().count();
            let update = fill(i18n::local(
                "skiffd {v} cannot hand its sessions to {VERSION}. Restart skiffd to use {VERSION}.",
                "skiffd {v} no puede pasar sus sesiones a {VERSION}. Reinicia skiffd para usar {VERSION}.",
                "skiffd {v} 无法将会话交给 {VERSION}。重启 skiffd 以使用 {VERSION}。",
            ), &[("v", v), ("VERSION", VERSION)]);
            let text = format!("{update} {}", tn("daemon.stops", n, &[]));
            (Kind::Outdated, text)
        })
    }

    // Identity belongs to the specific failed connection attempt. A retry
    // must not inherit a button that confirmed another Host's reply.
    fn warning_route(&self) -> u64 {
        if self.remote() {
            self.menu_generation(&self.hosts.shown).unwrap_or(self.hosts.generation)
        } else {
            self.hosts.generation
        }
    }

    fn daemon_panel(&self) -> Option<Kind> {
        let (route, kind) = self.hosts.restart.panel?;
        (route == self.warning_route() && self.daemon_warning()?.0 == kind).then_some(kind)
    }

    fn can_restart(&self, route: u64) -> bool {
        let (socket, _, mode) = &self.hosts.local;
        if !matches!(self.connection.update_offer, Offer::Restart)
            || self.remote() || route != self.hosts.generation || !mode.manages(socket)
        {
            return false;
        }
        let Some(peer) = &self.connection.restart_peer else { return false; };
        if self.hosts.down {
            // Retry only startup after a failed restart. Never shut down a replacement.
            return self.connection.client.is_closed()
                && matches!(self.hosts.restart.failure, Some((r, Kind::Failed, _)) if r == route)
                && matches!(socket.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        }
        self.connection.matches_clipboard_route(false) && peer.matches(socket)
    }

    fn daemon_action(&self, kind: Kind) -> Option<&'static str> {
        Some(tr(match kind {
            Kind::Remote | Kind::Unavailable | Kind::Newer => return None,
            Kind::Reload => "daemon.reload",
            Kind::Identity => "daemon.acceptIdentity",
            Kind::Update => "skiffAgent.updateSkiff",
            _ if self.hosts.restart.idle == Some(self.hosts.generation) => "daemon.cancelRestart",
            _ if self.can_restart(self.hosts.generation) => "daemon.restartDots",
            _ => return None,
        }))
    }

    pub(crate) fn daemon_badge(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (kind, message) = self.daemon_warning()?;
        let route = self.warning_route();
        let idle = self.hosts.restart.idle == Some(route);
        let (label, title) = kind.words();
        let t = self.tokens;
        let dot = if matches!(kind, Kind::Newer | Kind::Update) { t.done } else { t.waiting };
        let badge = Button::new("daemon-badge").focusable(false).h_full()
            .flex().gap(px(8.)).items_center().px(px(16.)).cursor_pointer()
            .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(rgb(t.text_2))
            .hover(|s| s.bg(t.hover()))
            .child(div().size(px(8.)).rounded_full().bg(rgb(dot)))
            .child(if idle { tr("daemon.restartsIdle") } else { label })
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.warning_route() != route { return; }
                this.hosts.restart.panel = Some((route, kind));
                this.hosts.restart.action = false;
                window.focus(&this.focus, cx);
                cx.notify();
            }));
        let popup = Popup::new("daemon-pop", badge).h_full().anchor(Anchor::TopRight).offset(px(4.));
        if self.daemon_panel().is_none() { return Some(popup.into_any_element()); }
        let button = |id: &'static str, text: &'static str, act: bool| {
            let mut b = if act && matches!(kind, Kind::Reload | Kind::Update) {
                self.main_btn(id)
            } else if act {
                Button::new(id).focusable(false).rounded(px(6.)).cursor_pointer()
                    .bg(rgb(t.danger)).text_color(rgb(t.danger_text))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(move |s| s.bg(rgb(crate::theme::mix(t.danger, 0xffffff, 0.1))))
            } else {
                self.std_btn(id)
            }.h(px(32.)).px(px(12.)).child(text);
            if self.hosts.restart.action == act { b = b.border_1().border_color(rgb(t.text_3)); }
            b.on_click(cx.listener(move |this, _, _, cx| {
                if this.hosts.restart.panel == Some((route, kind)) { this.daemon_choose(act, cx); }
            }))
        };
        let body = if idle { tn("daemon.idleWait", self.daemon_working(), &[]) } else { message };
        let panel = div().id("daemon-warning").occlude().w(px(360.)).rounded(px(8.)).shadow_lg()
            .bg(rgb(t.bg_panel)).border_1().border_color(rgb(t.rule_strong))
            .flex().flex_col().text_color(rgb(t.text)).text_size(px(13.))
            .child(div().px(px(20.)).py(px(16.)).text_size(px(16.)).font_weight(FontWeight::BOLD).child(title))
            .child(div().px(px(20.)).py(px(16.)).border_y_1().border_color(rgb(t.rule))
                .text_color(rgb(t.text_2)).line_height(px(21.)).child(body))
            .child(div().flex().items_center().justify_end().gap(px(8.)).h(px(56.)).px(px(20.))
                .child(button("daemon-later", tr(if idle { "daemon.keepWaiting" } else { "daemon.notNow" }), false))
                .children(self.daemon_action(kind).map(|text| button("daemon-act", text, true))));
        Some(popup.content(panel).into_any_element())
    }

    pub(crate) fn daemon_overlay(&self, _: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        self.daemon_panel()?;
        Some(div().id("daemon-outside").absolute().inset_0().occlude()
            .on_any_mouse_down(cx.listener(|this, _, _, cx| this.daemon_choose(false, cx)))
            .into_any_element())
    }

    pub(crate) fn daemon_blocks_input(&self) -> bool {
        self.hosts.restart.running == Some(self.hosts.generation) || self.daemon_panel().is_some()
    }

    pub(crate) fn daemon_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.hosts.restart.running == Some(self.hosts.generation) { return true; }
        let Some(kind) = self.daemon_panel() else { return false; };
        match e.keystroke.key.as_str() {
            "escape" => self.daemon_choose(false, cx),
            "tab" if self.daemon_action(kind).is_some() => {
                self.hosts.restart.action = !self.hosts.restart.action;
                cx.notify();
            }
            "enter" | "space" if !e.is_held => self.daemon_choose(self.hosts.restart.action, cx),
            _ => {}
        }
        true
    }

    fn daemon_choose(&mut self, act: bool, cx: &mut Context<Self>) {
        let kind = self.daemon_panel();
        self.hosts.restart.panel = None;
        cx.notify();
        let Some(kind) = kind.filter(|k| act && self.daemon_action(*k).is_some()) else { return; };
        if let Some(id) = self.hosts.shown.clone() {
            match kind {
                Kind::Identity => self.host_ask_identity(&id, cx),
                Kind::Update => {
                    self.hosts_manage(Page::List, cx);
                    self.host_check_update(id, false, cx);
                }
                _ => {}
            }
            return;
        }
        let route = self.hosts.generation;
        if kind == Kind::Reload {
            let _ = self.reload_daemon(route, false, cx);
        } else if self.hosts.restart.idle == Some(route) {
            self.hosts.restart.idle = None;
        } else if matches!(kind, Kind::Hung | Kind::Failed) || self.live_sessions().next().is_none() {
            self.restart_now(route, cx);
        } else {
            self.confirm = Some(Confirm { title: tr("daemon.restart").into(), body: String::new(),
                action: tr("daemon.restartNow").into(), act: Act::RestartDaemon(route) });
        }
    }

    /// Reloads skiffd onto the bundled one by itself when the handover
    /// keeps every session: after start, and after a package update in
    /// place. Once for each bundled version, never during a reload.
    pub(crate) fn auto_reload(&mut self, cx: &mut Context<Self>) {
        let Some(local) = self.host_route(&None) else { return; };
        self.with_host(local, |view| {
            let Offer::Reload(to) = &view.connection.update_offer else { return; };
            let state = &view.hosts.restart;
            if state.running.is_some() || state.auto.as_ref() == Some(to) || view.hosts.down {
                return;
            }
            let to = to.clone();
            if view.reload_daemon(local, true, cx) {
                view.hosts.restart.auto = Some(to);
            }
        });
    }

    /// Finds a skiffd that a package update put beside this app, and asks
    /// whether the running daemon can move onto it.
    pub(crate) fn watch_bundle(&mut self, cx: &mut Context<Self>) {
        let stamp = reload::bundled_stamp();
        let before = std::mem::replace(&mut self.hosts.restart.bundle, stamp);
        if before.is_none() || before == stamp || self.hosts.restart.running.is_some() {
            return;
        }
        let Some(local) = self.host_route(&None) else { return; };
        let Some(client) = self.with_host(local, |v| (!v.hosts.down).then(|| v.connection.client.clone())).flatten()
        else { return; };
        let task = self.rt.spawn(async move {
            anyhow::Ok(reload::check(&client.daemon_info().await?).await)
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(offer)) = task.await else { return; };
            let _ = this.update(cx, |view, cx| {
                if view.with_host(local, |v| v.connection.update_offer = offer).is_some() {
                    view.auto_reload(cx);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// False: a reload runs already, or the local client is gone.
    fn reload_daemon(&mut self, route: u64, auto: bool, cx: &mut Context<Self>) -> bool {
        if self.hosts.restart.running.is_some() || !self.connection.matches_clipboard_route(false) {
            return false;
        }
        self.hosts.restart.running = Some(route);
        self.hosts.restart.updating = true;
        let socket = self.hosts.local.0.clone();
        let client = self.connection.client.clone();
        let task = self.rt.spawn(async move { reload::run(&client, &socket).await });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = this.update(cx, |view, cx| {
                view.hosts.restart.running = None;
                view.hosts.restart.updating = false;
                // The normal disconnect handler may already have replaced the
                // local view. Report verification errors on that view too.
                let Some(local) = view.host_route(&None) else { return; };
                view.with_host(local, |view| {
                    if local == route && view.connection.client.is_closed() {
                        view.host_lost(cx);
                    }
                    let error = match result {
                        Ok(kept) if kept.lost.is_empty() => {
                            eprintln!("skiff-gpui: skiffd {} -> {}: {} sessions kept", kept.from, kept.to, kept.kept);
                            view.hosts.restart.auto_failed = None;
                            None
                        }
                        Ok(kept) => {
                            let names: Vec<String> = kept.lost.iter().map(|id| {
                                view.screens.iter().find(|s| s.info.id == *id)
                                    .map_or_else(|| id.clone(), |s| view.task_title(&s.info).to_string())
                            }).collect();
                            Some(i18n::arg("daemon.reloadLost", "ids", names.join(", ")))
                        }
                        Err(e) => {
                            if auto { view.hosts.restart.auto_failed = view.hosts.restart.auto.clone(); }
                            Some(i18n::arg("daemon.reloadError", "error", e))
                        }
                    };
                    if let Some(message) = error {
                        if view.hosts.down {
                            view.hosts.restart.reconnect_error = Some(message.clone());
                        }
                        view.error = Some(message);
                    }
                });
                cx.notify();
            });
        }).detach();
        true
    }

    pub(crate) fn restart_summary(&self) -> String {
        let mut lines = vec![tn("daemon.stops", self.live_sessions().count(), &[])];
        let waiting = self.live_sessions().filter(|s| s.state == SessionState::Waiting).count();
        for (key, n) in [("daemon.working", self.daemon_working()), ("daemon.waiting", waiting)] {
            if n > 0 { lines.push(tn(key, n, &[])); }
        }
        lines.join(if current() == "zh" { "" } else { " " })
    }

    pub(crate) fn restart_rows(&self) -> Vec<AnyElement> {
        let t = self.tokens;
        let mut groups: Vec<(String, Vec<&SessionInfo>)> = Vec::new();
        for s in self.live_sessions() {
            let place = self.session_place(s).map(|p| {
                let project = &self.projects[p.project];
                format!("{} / {}", project.name, branch_name(worktrees(project)[p.worktree]))
            }).unwrap_or_else(|| tr("daemon.other").into());
            if let Some((_, sessions)) = groups.iter_mut().find(|(name, _)| *name == place) {
                sessions.push(s);
            } else {
                groups.push((place, vec![s]));
            }
        }
        let mut rows = Vec::new();
        for (name, sessions) in groups {
            rows.push(div().pt(px(8.)).pb(px(4.)).text_size(px(12.)).text_color(rgb(t.text_3))
                .font_weight(FontWeight::SEMIBOLD).child(name).into_any_element());
            for s in sessions {
                let (color, state) = match s.state {
                    SessionState::Working => (t.working, "state.working"),
                    SessionState::Waiting => (t.waiting, "state.waiting"),
                    SessionState::Idle => (t.done, "state.idle"),
                    SessionState::Done => continue,
                };
                rows.push(div().flex().items_center().gap(px(8.)).py(px(4.)).text_size(px(12.))
                    .child(div().flex_none().size(px(8.)).rounded_full().bg(rgb(color)))
                    .child(div().flex_1().min_w_0().truncate().child(self.task_title(s)))
                    .child(div().text_color(rgb(t.text_3)).child(tr(state))).into_any_element());
            }
        }
        rows
    }

    pub(crate) fn restart_when_idle(&mut self, cx: &mut Context<Self>) {
        let Some(Act::RestartDaemon(route)) = self.confirm.as_ref().map(|c| &c.act) else { return; };
        if !self.can_restart(*route) || self.hosts.down || self.daemon_warning().is_none() { return; }
        self.hosts.restart.idle = Some(*route);
        self.confirm = None;
        self.restart_if_idle(cx);
        cx.notify();
    }

    pub(crate) fn restart_if_idle(&mut self, cx: &mut Context<Self>) {
        let route = self.hosts.generation;
        if self.hosts.restart.idle == Some(route) && !self.hosts.down && self.daemon_working() == 0 {
            self.restart_now(route, cx);
        }
    }

    pub(crate) fn restart_now(&mut self, route: u64, cx: &mut Context<Self>) {
        if self.hosts.restart.running.is_some() || self.daemon_warning().is_none()
            || !self.can_restart(route) { return; }
        let Some(peer) = self.connection.restart_peer.clone() else { return; };
        let (socket, _, mode) = self.hosts.local.clone();
        let client = self.connection.client.clone();
        let retry = self.hosts.down;
        let idle = self.hosts.restart.idle == Some(route);
        let confirmed: Vec<_> = self.live_sessions().map(|s| s.id.clone()).collect();
        self.hosts.restart.idle = None;
        self.hosts.restart.panel = None;
        self.hosts.restart.running = Some(route);
        let check = self.rt.spawn({
            let client = client.clone();
            let socket = socket.clone();
            async move {
                use std::os::unix::fs::PermissionsExt;
                let binary = std::env::current_exe()?.with_file_name("skiffd");
                let file = binary.symlink_metadata()?;
                anyhow::ensure!(file.is_file() && file.permissions().mode() & 0o111 != 0,
                    i18n::arg("peek.notFound", "name", binary.display()));
                if !retry {
                    tokio::time::timeout(Duration::from_secs(2), peer.verify(&socket, &client)).await??;
                }
                Ok::<_, anyhow::Error>(())
            }
        });
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result: anyhow::Result<()> = async {
                check.await??;
                // The ping can outlive the connection, or work can start while it is in flight.
                let valid = this.update(cx, |view, _| {
                    view.with_host(route, |v| {
                        v.can_restart(route) && v.hosts.down == retry
                            && std::sync::Arc::ptr_eq(&v.connection.client, &client)
                            && (!idle || v.daemon_working() == 0)
                            && (retry || v.live_sessions().all(|s| confirmed.contains(&s.id)))
                    })
                })?;
                anyhow::ensure!(valid == Some(true), i18n::local(
                    "The connection or session list changed.", "La conexión o la lista de sesiones cambió.", "连接或会话列表已更改。"));
                rt.spawn(async move {
                    if !retry {
                        // Only the confirmed client receives shutdown. Never signal a pid.
                        tokio::time::timeout(Duration::from_secs(3), client.shutdown()).await??;
                        for _ in 0..50 {
                            if client.is_closed() { break; }
                            tokio::time::sleep(Duration::from_millis(100)).await;
                        }
                        anyhow::ensure!(client.is_closed(), i18n::local("skiffd did not stop", "skiffd no se detuvo", "skiffd 未停止"));
                    }
                    tokio::task::spawn_blocking(move || mode.restart(&socket)).await?
                }).await??;
                Ok(())
            }.await;
            let _ = this.update(cx, |view, cx| {
                view.hosts.restart.running = None;
                if result.is_ok() { view.hosts.started = true; }
                view.with_host(route, |view| {
                    if view.connection.client.is_closed() {
                        view.host_lost(cx);
                    }
                    if let Err(e) = result {
                        if view.hosts.down {
                            view.hosts.restart.failure = Some((route, Kind::Failed, e.to_string()));
                        }
                        view.hosts.restart.action = false;
                        if !view.hosts.background && let Some((kind, _)) = view.daemon_warning()
                            && matches!(kind, Kind::Protocol | Kind::Hung | Kind::Failed)
                        {
                            view.hosts.restart.panel = Some((route, kind));
                        }
                        view.error = Some(e.to_string());
                    } else if let Some(a) = view.hosts.attempt_to(None) {
                        view.host_retry(a.n, cx);
                    }
                });
                cx.notify();
            });
        }).detach();
    }
}
