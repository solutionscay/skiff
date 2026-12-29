//! The side panel around the tree: the Tree | Skippers tabs, the Skiff
//! agent's row, the Skipper rows and the Skippers list, as
//! `workspace/skipperRows.ts`, `workspace/skippersView.ts`,
//! `styles/skippers.css` and `styles/tabs.css` draw them.
use gpui::{
    AnyElement, Context, FontWeight, Image, ImageFormat, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled,
    base::{Tab, Tabs},
    div, img, phi,
    prelude::FluentBuilder,
    px, rgb, svg,
};
use skiff_core::{
    project::AgentInfo,
    session::{SessionInfo, SessionState},
};

use crate::{Keys, Workspace, icons, tree::rgba_of};

/// The row key of the Skiff agent while it has no session.
pub const AGENT_KEY: &str = "skiff-agent";

/// Whose row it is.
#[derive(Clone, Copy, PartialEq)]
pub enum Crew {
    /// The Skiff agent: a 60px row with a 40px face, above the projects.
    Admiral,
    /// A fleet's Skipper: a 40px row with a 28px face, under its fleet head.
    Fleet,
    /// A project's Skipper: a 34px row with a 20px face, first under its project.
    Project,
}

impl Workspace {
    /// The agent the Skiff agent starts with: the one Settings names, else the first enabled.
    pub fn admiral_choice(&self) -> Option<&AgentInfo> {
        skiff_client::skipper::choose(self.agents.as_deref()?, self.agent_pick.as_deref())
    }

    /// The line of a Skiff agent with no session: "start claude".
    fn start_line(&self) -> String {
        match self.admiral_choice() {
            Some(a) => format!("start {}", a.id),
            None => "no agent on".into(),
        }
    }

    /// `#sidebar-view`: Tree | Skippers, half the panel each, as one tab
    /// list. The tab that is on has strong words on one soft rounded fill.
    /// The full height of a tab takes a press.
    pub fn view_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tokens;
        let tab = |id: &'static str, icon: &'static str, word: &'static str, skippers: bool| {
            let on = self.skippers_view == skippers;
            // `--btn-fill-2` for the tab that is on, `--field` under the pointer.
            let fill = rgba_of(t.text, if on { 0.14 } else { 0.06 });
            Tab::new(id)
                .selected(on)
                .group(id)
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(2.))
                .line_height(phi())
                .cursor_pointer()
                .child(
                    div()
                        .w_full()
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .text_color(rgb(if on { t.text } else { t.text_3 }))
                        .when(on, |d| d.bg(fill).font_weight(FontWeight::SEMIBOLD))
                        .when(!on, |d| {
                            d.group_hover(id, |s| s.bg(fill).text_color(rgb(t.text)))
                        })
                        .child(
                            svg()
                                .path(icons::path(icon))
                                .size(px(16.))
                                .flex_none()
                                .text_color(rgb(if on { t.text } else { t.text_3 })),
                        )
                        .child(word),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.skippers_view = skippers;
                    cx.notify();
                }))
        };
        // The side panel is one region with one stop, the current row: the
        // tabs are no stop. Ctrl+Alt+Shift+S switches the views.
        Tabs::new("sidebar-view")
            .tab_stop(false)
            .h(px(40.))
            .flex_none()
            .flex()
            .px(px(10.))
            .child(tab("tab-tree", "tab-tree", "Tree", false))
            .child(tab("tab-skippers", "tab-skippers", "Skippers", true))
            .into_any_element()
    }

    /// The signature color of the theme a Skipper's pane wears: its
    /// session theme, else its project's, else the app's.
    pub(crate) fn face_theme(&self, scope: Option<&str>) -> &str {
        let session = match scope {
            None => self.admiral(),
            Some(scope) => self.skipper_of(scope),
        }
        .map(|i| &self.screens[i].info);
        let project = match session {
            Some(s) => self
                .session_place(s)
                .map(|pl| self.projects[pl.project].name.as_str()),
            None => scope,
        };
        session
            .and_then(|s| s.theme.as_ref())
            .or_else(|| self.project_themes.get(project?))
            .and_then(|id| self.themes.get(id))
            .map_or(self.app_signature.as_str(), |t| t.2.as_str())
    }

    /// A Skipper's face, `size` px: the generated avatar of its own folder,
    /// else the one its name gives. `scope`: `None` for the Skiff agent, else
    /// the project name or `fleet:<name>`. The picture has a margin for fur
    /// and shadows, so it is drawn twice the face's size around it.
    pub fn face(&self, scope: Option<&str>, size: f32) -> AnyElement {
        use crate::face;
        let name = scope.unwrap_or("Admiral");
        let choice = self.avatars.get(scope.unwrap_or_default());
        let stored = choice.and_then(|c| c.1.as_deref());
        let color = face::avatar_color(name, stored, Some(self.face_theme(scope)));
        let seed = choice.map(|c| c.0);
        // Settings › Appearance › Avatar finish.
        let finish = self.avatar_finish;
        let key = format!("{name}\0{seed:?}\0{color}\0{size}\0{}", finish.as_str());
        let image = self
            .faces
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let svg = match scope {
                    None => face::admiral_svg(seed, &color, finish),
                    Some(scope) => face::skipper_svg(scope, seed, &color, finish),
                };
                std::sync::Arc::new(Image::from_bytes(
                    ImageFormat::Svg,
                    for_gpui(&svg, size).into_bytes(),
                ))
            })
            .clone();
        let scale = face::VIEW_SIDE / face::FACE_SIDE;
        let margin = size * face::VIEW_MARGIN / face::FACE_SIDE;
        div()
            .size(px(size))
            .flex_none()
            .relative()
            .child(
                img(image)
                    .absolute()
                    .left(px(-margin))
                    .top(px(-margin))
                    .size(px(size * scale)),
            )
            .into_any_element()
    }

    /// The title of a Skipper's work: its terminal title without leading marks.
    fn work_title(s: &SessionInfo) -> String {
        s.title
            .as_deref()
            .unwrap_or_default()
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .to_owned()
    }

    /// The Skiff agent's row or a Skipper's row in the tree: the face, the
    /// agent icon, the name, the title of its work, and the state mark at
    /// the row's end. `i`: its session; `None` for a Skiff agent that does
    /// not run, whose row starts it.
    pub fn crew_row(
        &self,
        who: Crew,
        i: Option<usize>,
        scope: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let s = i.map(|i| &self.screens[i].info);
        let key = match s {
            Some(s) => format!("session:{}", s.id),
            None => AGENT_KEY.to_owned(),
        };
        self.note_row(&key);
        let current = self.current.as_deref() == Some(key.as_str());
        let ringed = self.ringed(&key);
        let on_screen = s.is_some_and(|s| self.on_screen(&s.id));
        let waiting = s.is_some_and(|s| s.state == SessionState::Waiting);
        let (height, face, indent, name_size, title_size) = match who {
            Crew::Admiral => (60., 40., 12., 16., 13.),
            Crew::Fleet => (40., 28., 12., 14., 13.),
            Crew::Project => (34., 20., 22., 13., 12.),
        };
        let name = if who == Crew::Admiral {
            self.main_name.clone()
        } else {
            self.skipper_word.clone()
        };
        let kind = match s {
            Some(s) => icons::agent_kind(s),
            None => self
                .admiral_choice()
                .map_or("other", |a| icons::agent_id_kind(&a.id, &a.command)),
        };
        let title = match s {
            Some(s) => Self::work_title(s),
            None => self.start_line(),
        };
        let mut row = div()
            .id(SharedString::from(key.clone()))
            .h(px(height))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(indent))
            .pr(px(16.))
            .cursor_pointer();
        if who == Crew::Admiral {
            // Its own line closes the row.
            row = row.border_b_1().border_color(rgb(t.rule));
        }
        row = if waiting {
            row.bg(rgb(t.waiting_bg))
                .border_l_2()
                .border_color(rgb(t.waiting))
                .pl(px(indent - 2.))
        } else if current {
            row.bg(t.row_sel())
                .border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(indent - 2.))
        } else if on_screen {
            row.border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(indent - 2.))
                .hover(|st| st.bg(t.hover()))
        } else {
            row.hover(|st| st.bg(t.hover()))
        };
        let id = s.map(|s| s.id.clone());
        let menu_id = id.clone();
        // One amber count while Ledger tasks need the person: every row for
        // the Skiff agent, its own rows for a Skipper.
        let needs = s
            .map(|_| self.ledger_needs(if who == Crew::Admiral { None } else { scope }))
            .filter(|n| *n > 0)
            .map(|n| {
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .font_family("JetBrains Mono")
                    .text_size(px(11.))
                    .text_color(rgb(t.waiting))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(t.waiting)))
                    .child(n.to_string())
            });
        row.when(ringed, |d| d.border_t_1())
            .child(self.face(scope, face))
            .child(
                svg()
                    .path(icons::path(kind))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.ink(icons::agent_color(kind)))),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(name_size))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if waiting && !current {
                        t.waiting_text
                    } else {
                        t.text
                    }))
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(title_size))
                    .text_color(rgb(t.text_dim))
                    .child(title),
            )
            .children(needs)
            .children(s.and_then(|s| self.state_mark(s)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    if let Some(id) = &menu_id {
                        this.row_menu(id, e.position);
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_crew(id.as_deref());
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// A click on a Skipper's row: its pane shows and the row keeps the
    /// keys. With no session, the Skiff agent starts.
    pub fn open_crew(&mut self, session: Option<&str>) {
        match session {
            Some(id) => {
                self.show_session(id);
                self.keys = Keys::Tree;
            }
            None => {
                self.current = Some(AGENT_KEY.to_owned());
                self.keys = Keys::Tree;
                self.start_admiral();
            }
        }
    }

    /// Starts the Skiff agent. skiffd marks the session, and its row and pane
    /// show when the session arrives.
    pub fn start_admiral(&mut self) {
        if self.admiral_wanted {
            return;
        }
        // The `skiff` command here starts it on this computer's skiffd.
        if self.local_only("The Skippers") {
            return;
        }
        if self.admiral_choice().is_none() {
            self.error = Some("No agent is on. Turn one on in Settings › Agents.".into());
            return;
        }
        // The CLI can bootstrap a daemon and watcher. Live uses only this connection.
        if self.live() {
            self.admiral_wanted = true;
            let client = self.connection.client.clone();
            let errors = self.errors.clone();
            self.rt.spawn(async move {
                use skiff_client::skipper::{Open, open};
                let message = match open(&client, Open::Start).await {
                    Ok(Some(_)) => return,
                    Ok(None) => "Skiff did not start the Skiff agent".to_owned(),
                    Err(e) => format!("{e:#}"),
                };
                let _ = errors.try_send(message);
            });
            return;
        }
        let Some(skiff) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("skiff")))
            .filter(|p| p.is_file())
        else {
            self.error = Some("The skiff command is not beside this program".into());
            return;
        };
        self.admiral_wanted = true;
        let errors = self.errors.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new(skiff)
                .args(["skipper", "--no-attach"])
                .stdin(std::process::Stdio::null())
                .output();
            let failed = match out {
                Ok(o) if o.status.success() => return,
                Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_owned(),
                Err(e) => e.to_string(),
            };
            let _ = errors.try_send(failed);
        });
    }

    /// The Skippers list: the Skiff agent, then each fleet's and each
    /// project's Skipper that runs.
    pub fn skipper_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.skipper_row(Crew::Admiral, self.admiral(), None, cx)];
        let mut fleets: Vec<&str> = Vec::new();
        for p in &self.projects {
            if let Some(f) = p.fleet.as_deref()
                && !fleets.contains(&f)
            {
                fleets.push(f);
            }
        }
        for f in fleets {
            let scope = format!("fleet:{f}");
            if let Some(i) = self.skipper_of(&scope) {
                rows.push(self.skipper_row(Crew::Fleet, Some(i), Some(&scope), cx));
            }
        }
        for p in &self.projects {
            if let Some(i) = self.skipper_of(&p.name) {
                rows.push(self.skipper_row(Crew::Project, Some(i), Some(&p.name), cx));
            }
        }
        rows
    }

    /// The state word of a Skippers list row: the most urgent wins.
    fn state_word(
        &self,
        s: Option<&SessionInfo>,
    ) -> (&'static str, Option<&'static str>, u32, bool) {
        let t = self.tokens;
        let Some(s) = s else {
            return ("Not running", None, t.text_dim, false);
        };
        let exited = s.state == SessionState::Done || s.agent_exit.is_some();
        match s.state {
            SessionState::Waiting => ("Needs you", Some("bell"), t.waiting_text, true),
            SessionState::Working => ("Working", Some("working"), t.working, true),
            _ if s.unread => ("Done", Some("flag"), t.text_2, true),
            _ if !exited => ("Idle", None, t.text_dim, false),
            _ => ("Agent exited", Some("shell"), t.text_3, true),
        }
    }

    /// One Skipper in the Skippers list: 80px, a 48px face, then the name
    /// with the agent icon, the work, and the state word.
    fn skipper_row(
        &self,
        who: Crew,
        i: Option<usize>,
        scope: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let s = i.map(|i| &self.screens[i].info);
        let key = match s {
            Some(s) => format!("session:{}", s.id),
            None => AGENT_KEY.to_owned(),
        };
        self.note_row(&key);
        let current = self.current.as_deref() == Some(key.as_str());
        let ringed = self.ringed(&key);
        let on_screen = s.is_some_and(|s| self.on_screen(&s.id));
        let waiting = s.is_some_and(|s| s.state == SessionState::Waiting);
        let name = match (who, scope) {
            (Crew::Admiral, _) => self.main_name.clone(),
            (Crew::Fleet, Some(scope)) => scope.trim_start_matches("fleet:").to_owned(),
            (_, scope) => scope.unwrap_or_default().to_owned(),
        };
        let kind = match s {
            Some(s) => icons::agent_kind(s),
            None => self
                .admiral_choice()
                .map_or("other", |a| icons::agent_id_kind(&a.id, &a.command)),
        };
        // The latest line of its work: the program's message, the terminal title, else the agent's name.
        let latest = match s {
            None => self.start_line(),
            Some(s) => {
                let msg = s
                    .program_status
                    .as_ref()
                    .and_then(|p| p.msg.as_deref())
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
                let title = Some(Self::work_title(s)).filter(|x| !x.is_empty());
                msg.or(title).unwrap_or_else(|| kind.to_owned())
            }
        };
        let (word, mark, word_color, strong) = self.state_word(s);
        let mut row = div()
            .id(SharedString::from(format!("sk:{key}")))
            .h(px(80.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .pl(px(10.))
            .pr(px(16.))
            .cursor_pointer();
        row = if waiting {
            row.bg(rgb(t.waiting_bg))
                .border_l_2()
                .border_color(rgb(t.waiting))
                .pl(px(8.))
        } else if current {
            row.bg(t.row_sel())
                .border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(8.))
        } else if on_screen {
            row.border_l_2()
                .border_color(rgb(t.sel_bar))
                .pl(px(8.))
                .hover(|st| st.bg(t.hover()))
        } else {
            row.hover(|st| st.bg(t.hover()))
        };
        let id = s.map(|s| s.id.clone());
        let menu_id = id.clone();
        row.when(ringed, |d| d.border_t_1().border_b_1())
            .child(self.face(scope, 48.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(16.))
                                    .line_height(px(21.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text))
                                    .child(name),
                            )
                            .child(
                                svg()
                                    .path(icons::path(kind))
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(rgb(t.ink(icons::agent_color(kind)))),
                            )
                            .when(who == Crew::Fleet, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .text_color(rgb(t.text_dim))
                                        .child("fleet"),
                                )
                            }),
                    )
                    .when(!latest.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .line_height(px(18.))
                                .text_color(rgb(if current { t.text_2 } else { t.text_3 }))
                                .child(latest),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(rgb(word_color))
                            .when(strong, |d| d.font_weight(FontWeight::MEDIUM))
                            .children(mark.map(|m| {
                                svg()
                                    .path(icons::path(m))
                                    .size(px(12.))
                                    .flex_none()
                                    .text_color(rgb(word_color))
                            }))
                            .child(word),
                    ),
            )
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    if let Some(id) = &menu_id {
                        this.row_menu(id, e.position);
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_crew(id.as_deref());
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }
}

/// How much finer than its number the fur's noise is drawn. The desktop
/// app's web view draws the noise for each pixel of its 256px picture, four
/// to a face unit; resvg draws it for each unit.
const NOISE: f32 = 4.;

/// A face's SVG as GPUI 0.2 needs it. The picture is drawn at twice the size
/// it shows at, so its fur stays soft. GPUI reads an SVG picture's red and
/// blue the other way round, so one filter over the whole face swaps them.
pub(crate) fn for_gpui(svg: &str, size: f32) -> String {
    let side = (size * 4.).round();
    let svg = svg.replacen(
        "width=\"64\" height=\"64\"",
        &format!("width=\"{side}\" height=\"{side}\""),
        1,
    );
    // Every `baseFrequency`, one or two numbers, times NOISE.
    let mut out = String::with_capacity(svg.len() + 256);
    let mut rest = svg.as_str();
    const KEY: &str = "baseFrequency=\"";
    while let Some(at) = rest.find(KEY) {
        let (head, tail) = rest.split_at(at + KEY.len());
        out.push_str(head);
        let end = tail.find('"').unwrap_or(0);
        let scaled: Vec<String> = tail[..end]
            .split_whitespace()
            .map(|n| {
                n.parse::<f32>()
                    .map_or(n.to_owned(), |v| (v * NOISE).to_string())
            })
            .collect();
        out.push_str(&scaled.join(" "));
        rest = &tail[end..];
    }
    out.push_str(rest);
    let Some(open) = out.find('>').map(|i| i + 1) else {
        return out;
    };
    let Some(close) = out.rfind("</svg>") else {
        return out;
    };
    let swap = "<filter id=\"gpui-swap\" filterUnits=\"userSpaceOnUse\" x=\"-16\" y=\"-16\" width=\"64\" height=\"64\" color-interpolation-filters=\"sRGB\"><feColorMatrix type=\"matrix\" values=\"0 0 1 0 0 0 1 0 0 0 1 0 0 0 0 0 0 0 1 0\"/></filter><g filter=\"url(#gpui-swap)\">";
    out.insert_str(close, "</g>");
    out.insert_str(open, swap);
    out
}
