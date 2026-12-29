//! Help shares the command list with the palette. Only packaged Linux installs
//! already have a CLI on PATH. GPUI has no bundle installer or updater key.
use crate::i18n;
use super::Info;
use crate::{
    Workspace,
    i18n::{fill, tr},
    ui::{Act, Cmd, Confirm},
};
use gpui::{
    Anchor, AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Styled,
    base::{Button, Popup},
    div, px, rgb,
};

fn packaged_cli() -> Option<&'static str> {
    if cfg!(debug_assertions)
        || !cfg!(target_os = "linux")
        || std::env::var_os("APPIMAGE").is_some()
    {
        return None;
    }
    let cli = std::env::current_exe().ok()?.with_file_name("skiff");
    (cli == std::path::Path::new("/usr/bin/skiff") && cli.is_file()).then_some("/usr/bin/skiff")
}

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
                packaged_cli().is_some(),
            ),
            trace,
            command("cmd.copyReport", Act::CopyReport, self.latency.has_report()),
            command("cmd.reportIssue", Act::ReportIssue, external),
            command("cmd.checkUpdates", Act::CheckUpdates, true),
            command("cmd.about", Act::About, true),
        ]
    }

    pub fn ask_install_cli(&mut self) {
        if packaged_cli().is_some() {
            self.confirm = Some(Confirm {
                title: tr("installCli.title").into(),
                body: tr("installCli.body").into(),
                action: tr("installCli.action").into(),
                act: Act::InstallCli,
            });
        }
    }

    // cli_path::install on deb/rpm returns the adjacent binary without writing it.
    pub fn install_cli(&mut self) {
        if let Some(path) = packaged_cli() {
            self.error = None;
            self.cli_notice = Some(fill(tr("installCli.done"), &[("path", path)]));
        } else {
            self.error = Some(i18n::local("this build has no skiff CLI", "esta versión no incluye la CLI de skiff", "此版本未包含 skiff 命令行工具").into());
        }
    }

    pub fn update_badge(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.info != Some(Info::Updates) {
            return None;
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
            .child(tr("update.tagOff"))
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

    pub(super) fn update_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let reason = if cfg!(debug_assertions) {
            i18n::tr("gpui.development")
        } else {
            i18n::tr("gpui.noUpdateKey")
        };
        let close = |id: &'static str| {
            Button::new(id)
                .accessibility_label(tr("update.close"))
                .focusable(false)
                .cursor_pointer()
                .hover(|s| s.bg(t.btn_fill()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_info();
                    cx.notify();
                }))
        };
        div()
            .w(px(360.))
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
                            .child(tr("update.offTitle")),
                    )
                    .child(
                        div()
                            .text_color(rgb(t.text_3))
                            .font_family("JetBrains Mono")
                            .text_size(px(12.))
                            .child(skiff_client::skipper::CLI_VERSION),
                    )
                    .child(
                        close("update-x")
                            .h_full()
                            .w(px(56.))
                            .text_size(px(18.))
                            .child("×"),
                    ),
            )
            .child(
                div()
                    .px(px(20.))
                    .py(px(16.))
                    .text_color(rgb(t.text_2))
                    .child(reason),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .p(px(16.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(
                        close("update-close")
                            .rounded(px(6.))
                            .bg(t.btn_fill())
                            .h(px(32.))
                            .px(px(16.))
                            .child(tr("update.close")),
                    ),
            )
            .into_any_element()
    }
}
