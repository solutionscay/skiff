//! The Ledger's Schedules tab shares the editor with Settings. Its list and
//! detail page have separate scroll positions and never change the pane.
use crate::i18n;
use super::{
    Line, Mark, Tab,
    model::{St, Target},
};
use crate::{Keys, Workspace};
use gpui::{Context, ScrollHandle, Window, point, px};
use skiff_client::ledger::Row;

/// The countdown uses the Host time, rounded to the nearest minute.
pub(super) fn countdown(utc: &str) -> Option<String> {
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

impl Workspace {
    /// Settings Edit returns to this Host's Ledger. Keep the current
    /// Skipper when possible, otherwise use Admiral or a running Skipper.
    pub(crate) fn edit_series(&mut self, uid: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.remote() {
            return self.open_schedule(Some(uid), cx);
        }
        if self.ledger_connection().is_none() || !self.ledger.has_schedules {
            return;
        }
        if !self.ledger_wanted() {
            let skipper = self.admiral().or_else(|| {
                self.screens
                    .iter()
                    .position(|s| self.coordinator_of(&s.info.id).is_some())
            });
            let Some(i) = skipper else {
                return self.open_schedule(Some(uid), cx);
            };
            let id = self.screens[i].info.id.clone();
            self.end_preview();
            self.show_session(&id);
        }
        self.close_settings(window, cx);
        self.maximized = None;
        self.ledger.folded = false;
        self.ledger_settle(cx);
        self.set_tab(Tab::Schedules, cx);
        self.show_series(Some(uid), cx);
    }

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
        self.open_schedules(false, cx);
    }

    pub(crate) fn back_series(&mut self) {
        if self.ledger.editor.making() {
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
        let Some(s) = self
            .ledger
            .editor
            .list
            .iter()
            .find(|s| s.schedule.uid == uid)
        else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for run in &s.runs {
            let label = match run.status {
                "pending" | "running" => run.status,
                _ => run
                    .row
                    .reference
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .unwrap_or(run.status),
            };
            let title =
                crate::settings::schedules::date_time(&run.row.sent_at, !crate::timeset::hour12())
                    .unwrap_or_else(|| run.at.clone());
            lines.push(self.series_line(&run.row, title, label.to_owned(), Some(run.status)));
            for row in &run.kids {
                let pane = row
                    .pane_id
                    .as_ref()
                    .and_then(|id| self.find(id))
                    .map(|i| self.task_title(&self.screens[i].info));
                let title = if row.kind == "handoff" {
                    i18n::tr("schedules.handoff").to_owned()
                } else {
                    row.task.clone()
                };
                lines.push(self.series_line(
                    row,
                    title,
                    pane.or_else(|| row.task_type.clone()).unwrap_or_default(),
                    None,
                ));
            }
        }
        lines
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
