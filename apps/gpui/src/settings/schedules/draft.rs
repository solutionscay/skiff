//! Schedule edits are one CLI call. Leave the prompt file alone unless its text changed.
use super::{Form, Job, Source, Target, name_ok, saved_target};
use crate::{
    Workspace,
    i18n::{local, tr},
};
use gpui::Context;
use skiff_client::schedule::{Schedule, cron::Cron};

pub(super) const K_COUNT: &str = "set.schedules.count";
#[derive(Default)]
pub(super) struct Limits {
    pub continuous: bool,
    pub counted: bool,
    pub count: String,
}

impl Limits {
    pub(super) fn from_schedule(s: &Schedule) -> Self {
        Self {
            continuous: s.continuous,
            counted: s.max_runs.is_some(),
            count: s.max_runs.map(|n| n.to_string()).unwrap_or_default(),
        }
    }

    pub(super) fn limited(&self) -> bool {
        self.continuous || self.counted
    }

    pub(super) fn cap(&self) -> Result<Option<i64>, String> {
        if !self.limited() {
            return Ok(None);
        }
        self.count
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(|| {
                local(
                    "Enter a positive run count.",
                    "Indica un número de ejecuciones mayor que cero.",
                    "请输入正整数运行次数。",
                )
                .to_owned()
            })
    }
}

impl Form {
    pub(super) fn fixed_project(&self) -> Option<&str> {
        if let Some(Target::Type { project, .. }) = &self.target {
            return Some(project.as_str());
        }
        self.original
            .as_ref()
            .filter(|s| s.command.is_some())
            .and_then(|s| s.project.as_deref())
    }

    pub(super) fn goal(&self) -> Option<&Schedule> {
        self.original.as_ref().filter(|s| s.goal_check.is_some())
    }

    // Existing goal schedules keep their exact rule, including an absent cap.
    pub(super) fn run_limit(&self) -> Result<Option<i64>, String> {
        match self.goal() {
            Some(s) => Ok(s.max_runs),
            None => self.limits.cap(),
        }
    }
}

impl Workspace {
    fn schedule_args(&self, f: &Form) -> Result<Vec<String>, String> {
        let name = f.name.split_whitespace().collect::<Vec<_>>().join("-");
        if !name_ok(&name) {
            return Err(tr("schedules.badName").into());
        }
        let line = f.cron.split_whitespace().collect::<Vec<_>>().join(" ");
        let l = &f.limits;
        // A continuous schedule has no time: skiff clears its cron line.
        if !l.continuous {
            Cron::parse(&line).map_err(|_| {
                local(
                    "Invalid cron expression.",
                    "Expresión cron no válida.",
                    "cron 表达式无效。",
                )
                .to_owned()
            })?;
        }
        let cap = f.run_limit()?;
        let old = f.original.as_ref();
        let mut args = if let Some(s) = old {
            let mut args = vec!["edit".into(), s.uid.clone()];
            if name != s.name {
                args.push(format!("--name={name}"));
            }
            args
        } else {
            if f.text.trim().is_empty() {
                return Err(local("Enter a task.", "Escribe una tarea.", "请输入任务。").into());
            }
            vec!["add".into(), name]
        };
        if !l.continuous && old.is_none_or(|s| line != s.cron) {
            args.push(format!("--cron={line}"));
        }
        if old.is_some_and(|s| s.continuous) != l.continuous {
            args.push(format!("--continuous={}", l.continuous));
        }
        if old.is_none_or(|s| s.report) != f.report {
            args.push(format!("--report={}", f.report));
        }
        if old.and_then(|s| s.max_runs) != cap {
            args.push(format!("--max-runs={}", cap.unwrap_or(0)));
        }
        let target = old.and_then(saved_target);
        if let Some(x) = &f.target {
            if let Some((error, _)) = self.sched_faults(x).into_iter().next() {
                return Err(error);
            }
            if target.as_ref() != Some(x) {
                args.extend(self.sched_target_flags(x));
            }
        }
        let project = if let Some(goal) = f.goal() {
            goal.project.as_deref()
        } else if let Some(p) = f.fixed_project() {
            Some(p)
        } else {
            old.filter(|s| s.target.as_deref() != Some("type"))
                .and_then(|s| s.project.as_deref())
        };
        if old.and_then(|s| s.project.as_deref()) != project {
            args.push(format!("--project={}", project.unwrap_or_default()));
        }
        if old.is_none() || f.text_typed {
            // A trailing newline prevents a lone dash from reading stdin.
            args.push(format!("--text={}\n", f.text.trim()));
        }
        Ok(args)
    }

    /// The fields of a saved schedule differ from the schedule.
    pub(crate) fn schedule_edited(&self) -> bool {
        let st = &self.ledger.editor;
        let Some(f) = st.form.as_ref().filter(|f| f.editing) else {
            return false;
        };
        let Some(s) = f
            .uid
            .as_deref()
            .and_then(|uid| st.list.iter().find(|s| s.schedule.uid == uid))
        else {
            return false;
        };
        if f.text_typed {
            return true;
        }
        match self.schedule_args(f) {
            Ok(args) => args.len() > 2,
            Err(e) => self.schedule_args(&Form::saved(s)).err() != Some(e),
        }
    }

    pub(super) fn save_schedule(&mut self, cx: &mut Context<Self>) {
        let st = &self.ledger.editor;
        let Some(f) = st.form.as_ref() else { return };
        if f.making || st.socket != self.socket || self.schedule_source().is_none() {
            return;
        }
        let args = self.schedule_args(f);
        let Some(f) = self.ledger.editor.form.as_mut() else {
            return;
        };
        match args {
            Err(e) => f.save_error = Some(e),
            Ok(args) if args.len() == 2 => {
                self.dismiss_schedule_sheet(cx);
            }
            Ok(args) => {
                f.making = true;
                f.save_error = None;
                let uid = f.uid.clone();
                self.sched_queue(Job::Save { uid, args }, cx);
            }
        }
    }
}

pub(super) struct Preview {
    line: String,
    minute: i64,
    pub runs: Vec<String>,
}

impl Workspace {
    // A remote Host owns the clock and time zone for its cron expressions.
    // Keep the UTC slots so the editor and the list use the same display clock.
    pub(super) fn refresh_schedule_preview(&mut self, cx: &mut Context<Self>) {
        use std::time::{SystemTime, UNIX_EPOCH};
        let Some(f) = self.ledger.editor.form.as_ref() else {
            return;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let minute = now / 60;
        if f.limits.continuous
            || f.preview
                .as_ref()
                .is_some_and(|p| p.line == f.cron && p.minute == minute)
        {
            return;
        }
        let Some(source) = self.schedule_source() else {
            return;
        };
        let line = f.cron.clone();
        let rt = self.rt.clone();
        let Some(f) = self.ledger.editor.form.as_mut() else {
            return;
        };
        f.preview = Some(Preview {
            line: line.clone(),
            minute,
            runs: Vec::new(),
        });
        let Ok(cron) = Cron::parse(&line) else { return };
        let query = line.clone();
        self.bg(
            cx,
            move || match source {
                Source::Local(_) => cron
                    .next_runs(now, 3)
                    .into_iter()
                    .map(skiff_client::schedule::cron::utc)
                    .collect(),
                Source::Host(c) => rt
                    .block_on(skiff_client::host::data::cron_preview(&c, &query))
                    .map(|p| p.next_at)
                    .unwrap_or_default(),
            },
            move |this, runs, _| {
                if let Some(p) = this
                    .ledger
                    .editor
                    .form
                    .as_mut()
                    .and_then(|f| f.preview.as_mut())
                    && p.line == line
                    && p.minute == minute
                {
                    p.runs = runs;
                }
            },
        );
    }
}
