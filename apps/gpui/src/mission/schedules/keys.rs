use super::{Action, Key, SchedulePick, Section, marks::Win};
use crate::mission::{
    FIELD, Which,
    layout::{BoardCommand as C, Dir},
};
use crate::ui::{Act, CtxMenu, Entry, Item};
use crate::{Workspace, ledger::Stop};
use gpui::{Context, Modifiers, Window};
use gpui::{Pixels, Point, point};

impl Workspace {
    /// The shared controls draw the focus mark for the surface that owns Tab.
    pub(crate) fn mission_schedule_stop(&self) -> Option<Stop> {
        if self.mission.which != Which::Schedules || self.input_focus.is_some() {
            return None;
        }
        self.mission.schedules.sheet_stop
    }

    pub(crate) fn clear_sheet_stop(&mut self, cx: &mut Context<Self>) {
        if self.mission.schedules.sheet_stop.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn pick_mission_schedule(&mut self, pick: SchedulePick, cx: &mut Context<Self>) {
        if self.mission.open && self.mission.which == Which::Schedules {
            self.activate_schedule(&pick.0, pick.1, false, cx);
        }
    }

    pub(super) fn mission_schedule_menu(&mut self, key: Key, at: Point<Pixels>) {
        let board = &mut self.mission.schedules;
        let Some(row) = board.rows.iter().find(|r| r.key == key) else {
            return;
        };
        board.add = false;
        board.lit = Some(key.clone());
        let mut choices = vec![Action::Edit];
        if row.session.is_some() {
            choices.push(Action::Open);
        }
        if row.section != Section::Completed {
            if row.can_run {
                choices.push(Action::Run);
            }
            choices.push(if row.paused {
                Action::Resume
            } else {
                Action::Pause
            });
        }
        choices.push(Action::AskDelete);
        self.ctx = Some(CtxMenu {
            title: format!("{} · {}", row.name, row.scope),
            entries: choices
                .into_iter()
                .map(|action| {
                    Entry::Item(Item {
                        label: action.label().into(),
                        icon: None,
                        glyph: false,
                        flip: false,
                        hint: String::new(),
                        key: None,
                        danger: action == Action::AskDelete,
                        disabled: match action {
                            Action::Open | Action::Edit => false,
                            Action::Resume => row.busy || !row.can_resume,
                            _ => row.busy,
                        },
                        act: Act::MissionSchedule(SchedulePick(key.clone(), action)),
                    })
                })
                .collect(),
            at,
            pc: self.tokens.text_3,
            ..Default::default()
        });
    }

    pub(super) fn new_on_host(&mut self, route: u64, cx: &mut Context<Self>) {
        if self.hosts.generation != route || self.schedule_unavailable().is_some() {
            return;
        }
        self.input_focus = None;
        self.mission.schedules.sheet_stop = None;
        self.open_schedule(None, cx);
    }

    /// Resolve the row again at activation. A stale press cannot turn a
    /// Resume into a Pause, or follow a uid to a replacement connection.
    pub(super) fn activate_schedule(
        &mut self,
        key: &Key,
        action: Action,
        max: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(Some(row)) = self.with_host(key.route, |host| {
            if host.schedule_unavailable().is_some() {
                return None;
            }
            let s = host
                .ledger
                .editor
                .list
                .iter()
                .find(|s| s.schedule.uid == key.uid)?;
            Some(host.schedule_item(s, &host.shown_host_name()))
        }) else {
            return;
        };
        self.mission.schedules.lit = Some(key.clone());
        self.mission.schedules.add = false;
        self.input_focus = None;
        if action == Action::Open {
            if let Some(id) = row.session {
                self.mission_to(key.route, id, max);
            }
            return;
        }
        if row.busy && action != Action::Edit {
            return;
        }
        if action == Action::AskDelete {
            self.confirm = Some(Self::schedule_delete_confirm(
                &format!("{} · {}", row.name, row.scope),
                Act::MissionSchedule(SchedulePick(key.clone(), Action::Delete)),
            ));
            return;
        }
        if action == Action::Delete {
            self.with_host(key.route, |host| {
                host.pick_schedules("set.schedules.rm", &key.uid, cx)
            });
            return;
        }
        if action != Action::Edit {
            if row.section == Section::Completed {
                return;
            }
            let pick = match action {
                Action::Pause if !row.paused => "set.schedules.pause",
                Action::Resume if row.can_resume => "set.schedules.resume",
                Action::Run if row.can_run => "set.schedules.run-now",
                _ => return,
            };
            self.with_host(key.route, |host| host.pick_schedules(pick, &key.uid, cx));
            return;
        }
        // Fields belong to the window. Bring the owning Host forward before
        // constructing them. Transfer the list position, never the editor.
        if self.hosts.generation != key.route {
            let board = std::mem::take(&mut self.mission.schedules);
            self.close_mission(None, false);
            if !self.focus_route(key.route) {
                return;
            }
            self.mission.which = Which::Schedules;
            self.mission.schedules = board;
            self.open_mission(cx);
        }
        self.mission.schedules.sheet_stop = None;
        self.open_schedule(Some(key.uid.clone()), cx);
        // The Mission sheet is the fields. The Ledger shows the watch view.
        self.ledger.editor.edit_page();
    }

    pub(in crate::mission) fn schedule_command(&mut self, cmd: C, cx: &mut Context<Self>) -> bool {
        if self.ledger.editor.page().is_some() {
            if cmd == C::Close {
                self.dismiss_schedule_sheet(cx);
            }
            return true;
        }
        let now = crate::mission::now_ms() as f64;
        let board = &mut self.mission.schedules;
        let win = board.win;
        // The time keys move the window, as they do in the Recorder.
        let moved = match cmd {
            C::Move(Dir::Left) => Some(win.pan(-0.1, now)),
            C::Move(Dir::Right) => Some(win.pan(0.1, now)),
            C::PageBack => Some(win.pan(-0.5, now)),
            C::PageFwd => Some(win.pan(0.5, now)),
            C::ZoomIn => Some(win.span(false, now)),
            C::ZoomOut => Some(win.span(true, now)),
            C::Fit | C::End => Some(Win { start: None, ..win }),
            _ => None,
        };
        if let Some(win) = moved {
            board.set_win(win);
            return true;
        }
        let rows = &board.rows;
        let at = rows
            .iter()
            .position(|r| Some(&r.key) == board.lit.as_ref())
            .unwrap_or(0);
        let last = rows.len().saturating_sub(1);
        let index = match cmd {
            C::Move(Dir::Up) => at.saturating_sub(1),
            C::Move(Dir::Down) => (at + 1).min(last),
            C::NextWaiting => rows
                .iter()
                .enumerate()
                .cycle()
                .skip(at + 1)
                .take(rows.len())
                .find(|(_, r)| r.waiting)
                .map_or(at, |(i, _)| i),
            C::Menu => {
                if !board.add
                    && let Some(row) = rows.get(at)
                {
                    let key = row.key.clone();
                    // Under the row's name, where the row stands on screen.
                    let line = board.lines.iter().position(|line| match line {
                        super::Line::Row(i) => *i == at,
                        super::Line::Lane(l) => board.lanes[*l].rows == (at..at + 1),
                        _ => false,
                    });
                    let place = line
                        .and_then(|i| board.scroll.bounds_for_item(i))
                        .map_or(board.scroll.bounds().origin, |b| {
                            point(b.origin.x, b.origin.y + b.size.height)
                        });
                    let place = point(place.x + gpui::px(64.), place.y);
                    self.mission_schedule_menu(key, place);
                }
                return true;
            }
            C::Go | C::GoAlt | C::GoMax => {
                if board.add || rows.is_empty() && board.query.is_empty() {
                    self.new_on_host(self.hosts.generation, cx);
                } else if let Some(row) = rows.get(at) {
                    let action = match cmd {
                        C::GoAlt => row.action,
                        C::GoMax => Action::Open,
                        _ => Action::Edit,
                    };
                    let key = row.key.clone();
                    self.activate_schedule(&key, action, cmd == C::GoMax, cx);
                }
                return true;
            }
            C::Panel => return true,
            _ => return false,
        };
        board.add = false;
        if let Some(row) = rows.get(index) {
            board.lit = Some(row.key.clone());
            board.reveal(index);
        }
        true
    }

    pub(crate) fn schedule_board_focus(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.mission.which != Which::Schedules || self.ledger.editor.page().is_some() {
            return false;
        }
        let board = &self.mission.schedules;
        let handle = if board.add && self.schedule_unavailable().is_none() {
            &board.add_focus
        } else {
            &board.list_focus
        };
        window.focus(handle.get_or_init(|| cx.focus_handle()), cx);
        true
    }

    pub(crate) fn take_sheet_stop(&mut self, stop: Stop) {
        self.mission.schedules.sheet_stop = Some(stop);
    }

    pub(in crate::mission) fn schedule_key(
        &mut self,
        key: &str,
        mods: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let tab = key == "tab" && !mods.control && !mods.platform && !mods.alt;
        if self.ledger.editor.page().is_none() {
            if matches!(key, "menu" | "contextmenu") || key == "f10" && mods.shift {
                return Some(self.schedule_command(C::Menu, cx));
            }
            if self.mission.schedules.add
                && matches!(key, "enter" | "space")
                && !mods.modified()
                && self
                    .mission
                    .schedules
                    .add_focus
                    .get()
                    .is_some_and(|h| h.is_focused(window))
            {
                return Some(false);
            }
            if !tab {
                return None;
            }
            if self.schedule_unavailable().is_some() {
                self.mission.schedules.add = false;
                return Some(true);
            }
            self.input_focus = None;
            self.mission.schedules.add = !self.mission.schedules.add;
            return Some(true);
        }
        if key == "escape" {
            self.input_focus = None;
            self.dismiss_schedule_sheet(cx);
            self.mission.schedules.sheet_stop = None;
            return Some(true);
        }
        if tab {
            let stops = self.ledger.editor.stops();
            if stops.is_empty() {
                return Some(true);
            }
            let current = self
                .input_focus
                .as_deref()
                .filter(|v| *v != FIELD)
                .and_then(|name| {
                    stops
                        .iter()
                        .copied()
                        .find(|s| matches!(s, Stop::Field(id) if *id == name))
                })
                .or(self.mission.schedules.sheet_stop);
            self.input_blur(window, cx);
            let n = stops.len();
            let at = stops.iter().position(|s| Some(*s) == current);
            let to = if mods.shift {
                (at.unwrap_or(0) + n - 1) % n
            } else {
                at.map_or(0, |i| (i + 1) % n)
            };
            self.mission.schedules.sheet_stop = Some(stops[to]);
            self.ledger.editor.reveal_sheet_stop(stops[to]);
            if let Stop::Field(name) = stops[to] {
                self.input_focus = Some(name.to_owned());
                self.input_tabbed = true;
            }
            return Some(true);
        }
        if self.input_focus.is_some() {
            self.mission.schedules.sheet_stop = None;
            return Some(self.input_key(key, mods, window, cx));
        }
        // Base activates the focused button or group member on key release.
        Some(!matches!(key, "enter" | "space"))
    }
}
