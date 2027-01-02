//! Help shares the command list with the palette.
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
        let checking = self.updater.checking();
        #[cfg(target_os = "macos")]
        let checking = crate::macos_update::checking();
        if checking {
            command.label = tr("update.tagChecking").to_owned();
            command.on = false;
        }
        command
    }

    pub fn ask_install_cli(&mut self) {
        if cli_install::source(self.mode).is_some() {
            let links = cli_install::replacements();
            let body = if links.is_empty() {
                tr("installCli.body").into()
            } else {
                links
                    .iter()
                    .map(|link| {
                        let key = if link.broken {
                            "installCli.broken"
                        } else {
                            "installCli.classic"
                        };
                        fill(tr(key), &[("path", &link.path.to_string_lossy())])
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            self.confirm = Some(Confirm {
                title: tr("installCli.title").into(),
                body,
                action: tr("installCli.action").into(),
                act: Act::InstallCli(links),
            });
        }
    }

    pub fn install_cli(&mut self, links: Vec<cli_install::Replacement>, cx: &mut Context<Self>) {
        self.cli_notice = None;
        self.error = None;
        let Some(source) = cli_install::source(self.mode) else {
            self.error = Some(tr("gpui.unavailable").into());
            return;
        };
        let task = cx.background_spawn(async move { cli_install::install(source, links) });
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

    /// The update dialog: one title, one line, the link, and the two buttons
    /// in the confirm dialog's sizes. Progress and failure details show in it.
    #[cfg(target_os = "linux")]
    pub(super) fn update_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.tokens;
        let panel = self.updater.panel();
        // The ring shows after keyboard use, as on the confirm dialog.
        let ring = |choice| {
            if self.kbd && self.updater.selected == choice {
                rgb(t.text_3)
            } else {
                gpui::transparent_black().into()
            }
        };
        let press = |choice| cx.listener(move |this, _, _, cx| this.update_action(choice, cx));
        let foot = |button: Button, label: &'static str, choice| {
            button
                .accessibility_label(label)
                .flex_1()
                .min_w_0()
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(ring(choice))
                .child(label)
                .on_click(press(choice))
        };
        let link = |id: &'static str, label: &'static str, choice| {
            Button::new(id)
                .accessibility_label(label)
                .focusable(false)
                .flex_none()
                .cursor_pointer()
                .rounded(px(4.))
                .border_1()
                .border_color(ring(choice))
                .text_color(rgb(t.text))
                .underline()
                .child(label)
                .on_click(press(choice))
        };
        let notes = panel
            .notes
            .is_some()
            .then(|| link("update-notes", tr("update.whatsNew"), Choice::Notes));
        let progress = panel.progress.map(|(word, percent)| {
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .pt(px(4.))
                .child(self.progress_bar("update-progress", word.into(), percent, t.working))
                .child(div().text_size(px(12.)).child(word))
        });
        let details = (!panel.details.is_empty()).then(|| {
            let word = if self.updater.details {
                "update.hideDetails"
            } else {
                "update.showDetails"
            };
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.))
                .child(link("update-details", tr(word), Choice::Details))
                .children(self.updater.details.then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .text_size(px(12.))
                        .children(panel.details.iter().cloned())
                }))
        });
        let action = panel
            .action
            .map(|label| foot(self.main_btn("update-action"), label, Choice::Primary));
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
                    .px(px(20.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(16.))
                    .text_color(rgb(if panel.failed { t.error_text } else { t.text }))
                    .child(div().flex_1().min_w_0().truncate().child(panel.title)),
            )
            .children(
                (!panel.line.is_empty()
                    || notes.is_some()
                    || progress.is_some()
                    || details.is_some())
                .then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(8.))
                        .px(px(20.))
                        .py(px(16.))
                        .border_b_1()
                        .border_color(rgb(t.rule))
                        .line_height(px(21.))
                        .text_color(rgb(t.text_2))
                        .children((!panel.line.is_empty()).then_some(panel.line))
                        .children(notes)
                        .children(progress.map(|progress| progress.w_full()))
                        .children(details)
                }),
            )
            .child(
                div()
                    .h(px(56.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(20.))
                    .child(foot(self.std_btn("update-close"), panel.close, Choice::Close))
                    .children(action),
            )
            .into_any_element()
    }
}
