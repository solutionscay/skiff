//! The warning belongs to the shown connection. Only a user request can
//! arm a restart. Never carry it over to a replacement connection.
use crate::i18n;
use std::time::Duration;

use gpui::{Anchor, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Styled, Window, base::{Button, Popup}, div, px, rgb};
use skiff_core::{PROTOCOL, VERSION, session::{SessionInfo, SessionState}};

use super::Page;
use crate::{Workspace, i18n::{current, fill, tn, tr}, project::branch_name,
    ui::{Act, Confirm}, worktrees};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Outdated, Protocol, Newer, Hung, Failed, Remote, Identity, Update,
}

impl Kind {
    fn words(self) -> (&'static str, &'static str) {
        let (label, title) = match self {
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
    failure: Option<(u64, Kind, String)>,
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
        if self.connection.hung && !self.hosts.down {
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
        let order = skiff_core::compare_versions(v, VERSION);
        if self.connection.protocol != PROTOCOL {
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
        order.is_lt().then(|| {
            let n = self.live_sessions().count();
            let text = match current() {
                "es" => {
                    let sessions = if n == 1 { "1 sesión sigue activa".to_owned() } else { format!("{n} sesiones siguen activas") };
                    format!("skiffd {v} sigue en ejecución. La actualización a {VERSION} requiere un reinicio porque no se transfirieron las sesiones. {sessions} en {v} hasta el reinicio. El reinicio detiene las sesiones, inicia {VERSION} y abre un shell en la carpeta de cada panel.")
                }
                "zh" => format!("skiffd {v} 仍在运行。由于未能移交会话，需要重启才能完成到 {VERSION} 的更新。重启前，{n} 个会话继续在 {v} 上运行。重启会停止这些会话，启动 {VERSION}，并在每个窗格的原文件夹中打开 shell。"),
                _ => skiff_client::update::unfinished(
                    v, VERSION, "it did not hand over its sessions", Some(n), "Restart skiffd"),
            };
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

    fn daemon_action(&self, kind: Kind) -> Option<&'static str> {
        Some(tr(match kind {
            Kind::Remote => return None,
            Kind::Identity => "daemon.acceptIdentity",
            Kind::Update => "skiffAgent.updateSkiff",
            _ if self.live() => return None,
            _ if self.hosts.restart.idle == Some(self.hosts.generation) => "daemon.cancelRestart",
            _ => "daemon.restartDots",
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
            let mut b = if act && kind == Kind::Update {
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
        if self.hosts.restart.idle == Some(route) {
            self.hosts.restart.idle = None;
        } else if matches!(kind, Kind::Hung | Kind::Failed) || self.live_sessions().next().is_none() {
            self.restart_now(route, cx);
        } else {
            self.confirm = Some(Confirm { title: tr("daemon.restart").into(), body: String::new(),
                action: tr("daemon.restartNow").into(), act: Act::RestartDaemon(route) });
        }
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
        if *route != self.hosts.generation || self.remote() || self.live() { return; }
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
        if self.remote() || self.live() || self.hosts.generation != route
            || self.hosts.restart.running.is_some() || self.daemon_warning().is_none() { return; }
        let socket = self.hosts.local.0.clone();
        let client = self.connection.client.clone();
        let retry = self.hosts.down && client.is_closed();
        if !retry && !self.connection.matches_clipboard_route(false) { return; }
        let hung = self.connection.hung;
        self.hosts.restart.idle = None;
        self.hosts.restart.panel = None;
        self.hosts.restart.running = Some(route);
        let job = self.rt.spawn(async move {
            let path = skiff_core::config::config_path().with_file_name("local-host-id");
            let selection = skiff_client::host::local::HostSelection::new(socket.clone(), path);
            let _control = selection.process_control().ok_or_else(|| anyhow::anyhow!(i18n::local("skiffd on this Host is not managed by this app", "Esta aplicación no gestiona skiffd en este Host", "此应用不管理该 Host 上的 skiffd")))?;
            anyhow::ensure!(!skiff_core::state::is_live(&socket), i18n::local("refusing the live Skiff socket", "Se rechazó el socket de Skiff en uso", "已拒绝使用运行中的 Skiff 套接字"));
            let binary = std::env::current_exe()?.with_file_name("skiffd");
            anyhow::ensure!(binary.is_file(), i18n::arg("peek.notFound", "name", binary.display()));
            if !retry {
                // A forwarded socket names the forwarding process, not skiffd.
                // Send shutdown only to the original socket client. Never signal a pid.
                anyhow::ensure!(!socket.is_symlink(), i18n::local("refusing a linked socket", "Se rechazó un enlace simbólico a un socket", "已拒绝使用指向套接字的符号链接"));
                if !hung {
                    let hello = tokio::time::timeout(Duration::from_secs(2), client.daemon_info()).await??;
                    if let (Some(peer), Some(pid)) = (client.daemon_pid, hello.pid) {
                        anyhow::ensure!(peer > 0 && peer as u32 == pid, i18n::local("skiffd identity changed", "La identidad de skiffd cambió", "skiffd 身份已更改"));
                    }
                }
                tokio::time::timeout(Duration::from_secs(3), client.shutdown()).await??;
                for _ in 0..50 {
                    if client.is_closed() { break; }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                anyhow::ensure!(client.is_closed(), i18n::local("skiffd did not stop", "skiffd no se detuvo", "skiffd 未停止"));
            }
            tokio::task::spawn_blocking(move || {
                let dir = socket.parent().ok_or_else(|| anyhow::anyhow!(i18n::local("the socket has no private state", "El socket no tiene estado privado", "此套接字没有私有状态")))?;
                crate::launch::start_daemon(dir, &socket, false)
            }).await?
        });
        cx.spawn(async move |this, cx| {
            let result = job.await.map_err(anyhow::Error::from).and_then(|r| r);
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
