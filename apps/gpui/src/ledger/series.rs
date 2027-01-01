//! The Ledger's Schedules tab shares the editor with Mission control. Its list and
//! detail page have separate scroll positions and never change the pane.
use crate::i18n;
use super::{
    Item, Line, Mark, Tab,
    model::{St, Target},
};
use crate::{
    Keys, Workspace,
    ui::{Act, Confirm},
};
use gpui::{Context, ScrollHandle, Window, point, px};
use skiff_client::ledger::Row;

/// The countdown uses the Host time, rounded to the nearest minute.
pub(crate) fn countdown(utc: &str) -> Option<String> {
    let at = skiff_client::schedule::cron::parse_utc(utc)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    let minutes = ((at - now + 30) / 60).max(1);
    let hours = minutes / 60;
    Some(if hours >= 24 {
        i18n::fill(i18n::tr("usage.in.days"), &[("d", &(hours / 24).to_string()), ("h", &(hours % 24).to_string())])
    } else if hours > 0 {
        i18n::arg("usage.in.hours", "h", &hours)
    } else {
        i18n::arg("usage.in.minutes", "m", &minutes)
    })
}

/// Where a press on a run goes.
pub(crate) enum RunGo {
    /// The row of the run's agent step in Tasks.
    Row(String),
    Open(Target),
}

impl Workspace {
    pub(crate) fn show_series(&mut self, uid: Option<String>, cx: &mut Context<Self>) {
        if !self.ledger_shown() || self.ledger.tab != Tab::Schedules || self.ledger.editor.making()
        {
            return;
        }
        if self.ledger.list_scroll.is_none() {
            self.ledger.list_scroll = Some(self.ledger.scroll.clone());
        }
        self.ledger.scroll = ScrollHandle::new();
        self.ledger.lit = None;
        self.ledger.stop = None;
        self.keys = Keys::Ledger;
        self.open_schedule(uid, cx);
        self.load_schedules(cx);
    }

    pub(crate) fn back_series(&mut self) {
        if self.ledger.editor.making() {
            return;
        }
        // The fields of a saved schedule go back to its watch view, and drop the changes.
        if !self.mission.open
            && self.ledger.editor.editing_saved()
            && let Some(uid) = self.ledger.editor.page().flatten().map(str::to_owned)
        {
            self.schedule_show_watch(&uid);
            return;
        }
        self.ledger.lit = self
            .park_schedule()
            .flatten()
            .map(|uid| format!("sc:{uid}"));
        self.ledger.stop = None;
        if let Some(scroll) = self.ledger.list_scroll.take() {
            self.ledger.scroll = scroll;
        }
        self.keys = Keys::Ledger;
    }

    /// Esc and Back on a schedule's page. The changed fields of a saved
    /// schedule ask first.
    pub(crate) fn leave_series(&mut self) {
        if !self.mission.open && self.schedule_edited() {
            let name = self
                .ledger
                .editor
                .page()
                .flatten()
                .and_then(|uid| self.ledger.editor.list.iter().find(|s| s.schedule.uid == uid))
                .map(|s| s.schedule.name.clone())
                .unwrap_or_default();
            self.confirm = Some(Confirm {
                title: i18n::arg("gpui.dropEditsTitle", "name", &name),
                body: i18n::tr("gpui.dropEditsBody").to_owned(),
                action: i18n::tr("gpui.dropEdits").to_owned(),
                act: Act::DropScheduleEdits,
            });
            return;
        }
        self.back_series();
    }

    /// Esc in a field of the page: the keys stay on the field's stop.
    pub(crate) fn series_field_left(&mut self, name: &str) {
        self.keys = Keys::Ledger;
        self.ledger.stop = self
            .ledger_stops()
            .into_iter()
            .find(|s| matches!(s, super::Stop::Field(id) if *id == name));
    }

    /// The Menu key and Shift+F10 while the Schedules view has the keys.
    /// False: another view, or the keys are elsewhere.
    pub(crate) fn schedules_menu_key(&mut self, window: &Window) -> bool {
        if self.keys != Keys::Ledger || self.ledger.tab != Tab::Schedules {
            return false;
        }
        self.series_menu_key(window);
        true
    }

    pub(super) fn series_menu_key(&mut self, window: &Window) {
        let uid = match self.ledger.editor.page() {
            Some(id) => id.map(str::to_owned),
            None => self
                .ledger_lit()
                .and_then(|k| k.strip_prefix("sc:").map(str::to_owned)),
        };
        if let Some(uid) = uid {
            self.schedule_menu(
                &uid,
                point(window.viewport_size().width - px(190.), px(120.)),
                true,
            );
        }
    }

    pub(super) fn series_lines(&self) -> Vec<Line> {
        let Some(Some(uid)) = self.ledger.editor.page() else {
            return Vec::new();
        };
        if !self.ledger.editor.watching() {
            return Vec::new();
        }
        let Some(s) = self
            .ledger
            .editor
            .list
            .iter()
            .find(|s| s.schedule.uid == uid)
        else {
            return Vec::new();
        };
        // The watch view shows the last runs. The arrows step them, and Enter opens one in Tasks.
        s.runs
            .iter()
            .take(crate::settings::schedules::RUNS)
            .map(|run| {
                let title = crate::settings::schedules::date_time(
                    &run.row.sent_at,
                    !crate::timeset::hour12(),
                )
                .unwrap_or_else(|| run.at.clone());
                self.series_line(&run.row, title, run.status.to_owned(), Some(run.status))
            })
            .collect()
    }

    /// The page's list starts at its top.
    pub(crate) fn series_scroll_top(&mut self) {
        self.ledger.scroll = ScrollHandle::new();
    }

    /// Where a run of the watch view goes: an open run's live session, else
    /// its agent step's row in Tasks, else its result. Tasks does not list a
    /// run, nor the steps of a closed run.
    pub(crate) fn run_target(&self, uid: &str) -> Option<RunGo> {
        let run = self
            .ledger
            .editor
            .list
            .iter()
            .flat_map(|s| s.runs.iter())
            .find(|r| r.row.uid == uid)?;
        if matches!(run.status, "pending" | "running")
            && let Some(id) = run
                .kids
                .iter()
                .rev()
                .chain(std::iter::once(&run.row))
                .filter(|r| r.state != "done")
                .filter(|r| r.socket.as_ref().is_none_or(|v| v == &self.socket))
                .find_map(|r| r.pane_id.clone().filter(|id| self.find(id).is_some()))
        {
            return Some(RunGo::Open(Target::Pane(id)));
        }
        let view = self.ledger_view_of(self.ledger_filter().as_deref());
        let step = run.kids.iter().find(|k| {
            view.items
                .iter()
                .any(|i| matches!(i, Item::Line(l) if l.uid == k.uid))
        });
        if let Some(k) = step {
            return Some(RunGo::Row(k.uid.clone()));
        }
        self.ledger
            .results
            .contains(uid)
            .then(|| RunGo::Open(Target::Result(uid.to_owned())))
    }

    /// What a click on a run of the watch view does, for its tooltip.
    pub(crate) fn run_click_words(&self, uid: &str) -> Option<&'static str> {
        Some(match self.run_target(uid)? {
            RunGo::Open(Target::Pane(_)) => i18n::tr("gpui.openSession"),
            RunGo::Open(_) => i18n::tr("gpui.openResult"),
            RunGo::Row(_) => i18n::tr("gpui.showInTasks"),
        })
    }

    /// A run of the watch view: an open run's session shows and takes the
    /// keys, else its row comes into sight in Tasks and flashes, else its
    /// result opens.
    pub(crate) fn open_run_in_tasks(&mut self, uid: &str, cx: &mut Context<Self>) {
        if self.ledger.editor.making() {
            return;
        }
        match self.run_target(uid) {
            Some(RunGo::Row(row)) => {
                self.back_series();
                self.set_tab(Tab::Tasks, cx);
                self.keys = Keys::Ledger;
                self.ledger.stop = None;
                self.ledger.lit = Some(row.clone());
                self.reveal_row(&row);
                let seq = self.ledger.flash.as_ref().map_or(0, |f| f.1) + 1;
                self.ledger.flash = Some((row, seq, std::time::Instant::now()));
            }
            Some(RunGo::Open(target)) => self.ledger_open(target, cx),
            None => {}
        }
    }

    fn series_line(&self, row: &Row, title: String, label: String, run: Option<&str>) -> Line {
        let head = row.kind == "handoff";
        let st = match run.unwrap_or(&row.state) {
            "pending" => St::Pending,
            "succeeded" | "failed" | "done" => St::Done,
            _ => St::Sent,
        };
        let pane = row.pane_id.clone().filter(|id| {
            run.is_none()
                && row.state != "done"
                && self.find(id).is_some()
                && row.socket.as_ref().is_none_or(|v| v == &self.socket)
        });
        let click = pane.clone().map(Target::Pane).or_else(|| {
            self.ledger
                .results
                .contains(&row.uid)
                .then(|| Target::Result(row.uid.clone()))
        });
        let mark = if head && !row.project.is_empty() {
            Mark::Face(row.project.clone())
        } else {
            Mark::State(match (run, st) {
                (Some("failed"), _) => "failed",
                (_, St::Pending) => "none",
                (_, St::Done) => "closed",
                _ => "working",
            })
        };
        Line {
            uid: row.uid.clone(),
            title,
            label,
            st,
            need: false,
            head,
            depth: u8::from(run.is_none()),
            fin: false,
            count: None,
            pane,
            click,
            icon: None,
            mark,
        }
    }
}
