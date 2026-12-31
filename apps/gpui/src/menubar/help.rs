//! Help shares the command list with the palette. Sparkle owns the macOS update window.
#[cfg(target_os = "linux")]
use super::Info;
use super::cli_install;
use crate::i18n;
#[cfg(target_os = "linux")]
use crate::updater::Choice;
use crate::{
    Workspace,
    i18n::{fill, tr},
    ui::{Act, Cmd, Confirm},
};
#[cfg(target_os = "linux")]
use gpui::{Anchor, FontWeight, MouseButton, base::Popup, div, rgb};
use gpui::{
    AnyElement, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Styled,
    base::Button, px,
};

impl Workspace {
    pub fn help_commands(&self) -> [Cmd; 8] {
        let command = |id, act, on| Cmd {
            section: "Help",
            id,
            label: tr(id).to_owned(),
            key: (id == "cmd.shortcuts").then_some("f1"),
            act,
            on,
        };
        let mut trace = command("cmd.startTrace", Act::ToggleTrace, true);
        if self.latency.running() {
            trace.label = tr("cmd.stopTrace").to_owned();
        }
        let external = !cfg!(debug_assertions);
        [
            command("cmd.shortcuts", Act::Shortcuts, true),
            command("cmd.openConfig", Act::OpenConfig, external),
            command(
                "cmd.installCli",
                Act::AskInstallCli,
                cli_install::source(self.mode).is_some(),
            ),
            trace,
            command("cmd.copyReport", Act::CopyReport, self.latency.has_report()),
            command("cmd.reportIssue", Act::ReportIssue, external),
            self.check_updates_command(command("cmd.checkUpdates", Act::CheckUpdates, true)),
            command("cmd.about", Act::About, true),
        ]
    }

    /// While a requested check runs, the item is off and says so.
    fn check_updates_command(&self, mut command: Cmd) -> Cmd {
        #[cfg(target_os = "linux")]
        if self.updater.checking() {
            command.label = tr("update.tagChecking").to_owned();
            command.on = false;
        }
        command
    }

    pub fn ask_install_cli(&mut self) {
        if cli_install::source(self.mode).is_some() {
            self.confirm = Some(Confirm {
                title: tr("installCli.title").into(),
                body: tr("installCli.body").into(),
                action: tr("installCli.action").into(),
                act: Act::InstallCli,
            });
        }
    }

    pub fn install_cli(&mut self, cx: &mut Context<Self>) {
        self.cli_notice = None;
        self.error = None;
        let Some(source) = cli_install::source(self.mode) else {
            self.error = Some(tr("gpui.unavailable").into());
            return;
        };
        let task = cx.background_spawn(async move { cli_install::install(source) });
        Self::window_task(cx, task, |this, result, cx| {
            match result {
                Ok(path) => {
                    let message = if cli_install::on_path(&path) {
                        tr("installCli.done")
                    } else {
                        i18n::local(
                            "Installed {path}. Add its folder to PATH.",
                            "Se instaló {path}. Añade su carpeta a PATH.",
                            "已安装 {path}。请将其所在目录添加到 PATH。",
                        )
                    };
                    this.cli_notice = Some(fill(message, &[("path", &path.to_string_lossy())]));
                }
                Err(error) => this.error = Some(format!("{error:#}")),
            }
            cx.notify();
        })
        .detach();
    }

    fn update_button(&self, label: &'static str, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        Button::new("update-available")
            .accessibility_label(label)
            .text_size(px(12.))
            .hover(move |s| s.bg(t.hover()))
            .h_full()
            .px(px(16.))
            .cursor_pointer()
            .child(label)
            .on_click(cx.listener(|this, _, window, cx| {
                this.run(Act::CheckUpdates, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    #[cfg(target_os = "macos")]
    pub fn update_badge(&self, cx: &Context<Self>) -> Option<AnyElement> {
        crate::macos_update::update_available()
            .then(|| self.update_button(tr("daemon.badgeUpdate"), cx))
    }

    #[cfg(target_os = "linux")]
    pub fn update_badge(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.info != Some(Info::Updates) {
            return self
                .updater
                .badge()
                .map(|label| self.update_button(label, cx));
        }
        let t = self.tokens;
        let badge = Button::new("update-badge")
            .focusable(false)
            .h_full()
            .px(px(16.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_2))
            .hover(|s| s.bg(t.btn_fill()))
            .child(self.updater.panel().tag)
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_info();
                cx.notify();
            }));
        Some(
            Popup::new("update-pop", badge)
                .h_full()
                .anchor(Anchor::TopRight)
                .offset(px(4.))
                .content(self.update_panel(cx))
                .into_any_element(),
        )
    }

    #[cfg(target_os = "linux")]
    pub(super) fn update_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let panel = self.updater.panel();
        let button = |id: &'static str, label: &'static str, choice| {
            self.std_btn(id)
                .accessibility_label(label)
                .border_1()
                .border_color(rgb(if self.updater.selected == choice {
                    t.text
                } else {
                    t.rule_strong
                }))
                .h(px(32.))
                .px(px(12.))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.update_action(choice, cx)))
        };
        let action = panel
            .action
            .map(|label| button("update-action", label, Choice::Primary));
        let manual = self
            .updater
            .manual()
            .then(|| button("update-manual", tr("gpui.showPackage"), Choice::Folder));
        let close = Button::new("update-x")
            .accessibility_label(tr("update.close"))
            .focusable(false)
            .cursor_pointer()
            .hover(|s| s.bg(t.btn_fill()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_info();
                cx.notify();
            }));
        div()
            .w(px(420.))
            .max_w_full()
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(t.rule_strong))
            .bg(rgb(t.bg_panel))
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .text_color(rgb(t.text))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(56.))
                    .pl(px(20.))
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(16.))
                            .child(panel.title),
                    )
                    .child(
                        div()
                            .text_color(rgb(t.text_3))
                            .font_family("JetBrains Mono")
                            .text_size(px(12.))
                            .child(env!("CARGO_PKG_VERSION")),
                    )
                    .child(close.h_full().w(px(56.)).text_size(px(18.)).child("×")),
            )
            .child(
                div()
                    .px(px(20.))
                    .py(px(16.))
                    .text_color(rgb(t.text_2))
                    .child(panel.body),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .flex_wrap()
                    .gap(px(8.))
                    .p(px(16.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(button("update-close", tr("update.close"), Choice::Close))
                    .children(action)
                    .children(manual),
            )
            .into_any_element()
    }
}
