//! Schedule edits are one CLI call. Leave the prompt file alone unless its text changed.
use super::{Form, Job, Source, Target, name_ok, saved_target};
use crate::{
    Workspace,
    i18n::{local, tr},
};
use gpui::Context;
use skiff_client::schedule::{Schedule, cron::Cron};
use std::path::Path;

pub(super) const K_COUNT: &str = "set.schedules.count";
pub(super) const K_CHECK: &str = "set.schedules.goal";

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Mode {
    #[default]
    Keep,
    Count,
    Goal,
}

#[derive(Default)]
pub(super) struct Limits {
    pub continuous: bool,
    pub mode: Mode,
    pub capped: bool,
    pub count: String,
    pub check: String,
    pub project: String,
}

impl Limits {
    pub(super) fn from_schedule(s: &Schedule) -> Self {
        Self {
            continuous: s.continuous,
            mode: if s.goal_check.is_some() {
                Mode::Goal
            } else if s.max_runs.is_some() {
                Mode::Count
            } else {
                Mode::Keep
            },
            capped: s.max_runs.is_some(),
            count: s.max_runs.map(|n| n.to_string()).unwrap_or_default(),
            check: s.goal_check.clone().unwrap_or_default(),
            project: s.project.clone().unwrap_or_default(),
        }
    }

    pub(super) fn limited(&self) -> bool {
        self.mode == Mode::Count || (self.mode == Mode::Goal && self.capped)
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

    pub(super) fn check_project(&self) -> &str {
        if let Some(project) = self.fixed_project() {
            return project;
        }
        if self.limits.project.is_empty()
            && let Some(Target::Skipper(owner)) = &self.target
            && owner != "grand"
            && !owner.starts_with("fleet:")
        {
            return owner;
        }
        &self.limits.project
    }
}

impl Workspace {
    fn schedule_args(&self, f: &Form) -> Result<Vec<String>, String> {
        let name = f.name.split_whitespace().collect::<Vec<_>>().join("-");
        if !name_ok(&name) {
            return Err(tr("schedules.badName").into());
        }
        let line = f.cron.split_whitespace().collect::<Vec<_>>().join(" ");
        Cron::parse(&line).map_err(|_| {
            local(
                "Invalid cron expression.",
                "Expresión cron no válida.",
                "cron 表达式无效。",
            )
            .to_owned()
        })?;
        let l = &f.limits;
        let cap = l.cap()?;
        let check = if l.mode == Mode::Goal {
            if f.check_project().is_empty() {
                return Err(
                    local("Select a project.", "Elige un proyecto.", "请选择项目。").into(),
                );
            }
            if l.check.trim().is_empty() {
                return Err(local(
                    "Select a check.",
                    "Elige una comprobación.",
                    "请选择检查命令。",
                )
                .into());
            }
            Some(l.check.trim())
        } else {
            None
        };
        if l.continuous && cap.is_none() && check.is_none() {
            return Err(local(
                "Continuous runs need a count or a goal.",
                "La ejecución continua requiere un límite o un objetivo.",
                "连续运行需要次数或目标。",
            )
            .into());
        }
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
        if old.is_none_or(|s| line != s.cron) {
            args.push(format!("--cron={line}"));
        }
        if old.is_some_and(|s| s.continuous) != l.continuous {
            args.push(format!("--continuous={}", l.continuous));
        }
        if old.and_then(|s| s.max_runs) != cap {
            args.push(format!("--max-runs={}", cap.unwrap_or(0)));
        }
        if old.and_then(|s| s.goal_check.as_deref()) != check {
            args.push(format!("--goal-check={}", check.unwrap_or_default()));
        }
        let target = old.and_then(saved_target);
        if let Some(x) = &f.target {
            if let Some((error, _)) = self.sched_faults(x).into_iter().next() {
                return Err(error);
            }
            if target.as_ref() != Some(x) {
                // Project is emitted separately below, once for both the task and check.
                args.extend(self.sched_target_flags(x));
            }
        }
        let project = if check.is_some() {
            Some(f.check_project())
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

    pub(super) fn pick_check(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let Some(f) = self.ledger.editor.form.as_mut() else {
            return;
        };
        f.save_error = None;
        if key == "check-project" {
            f.limits.project = value.into();
            self.detect_schedule_checks(cx);
        } else {
            f.limits.check = value.into();
            self.input_put(K_CHECK, value);
        }
        cx.notify();
    }

    pub(super) fn detect_schedule_checks(&mut self, cx: &mut Context<Self>) {
        if self.remote() {
            return;
        }
        let Some(f) = &self.ledger.editor.form else {
            return;
        };
        if f.limits.mode != Mode::Goal {
            return;
        }
        let project = f.check_project().to_owned();
        let Some(p) = self
            .projects
            .iter()
            .find(|p| p.name == project && !p.closed)
        else {
            return;
        };
        let root = p.path.clone();
        self.bg(
            cx,
            move || checks(&root),
            move |this, list, _| {
                this.ledger.editor.checks.insert(project, list);
            },
        );
    }
}

// Read manifest names only. Never execute a project script during discovery.
fn checks(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let package = root.join("package.json");
    if package.is_file()
        && let Ok(bytes) = std::fs::read(package)
        && let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(scripts) = json.get("scripts").and_then(|v| v.as_object())
    {
        let tool = if root.join("pnpm-lock.yaml").is_file() {
            "pnpm"
        } else if root.join("yarn.lock").is_file() {
            "yarn"
        } else {
            "npm"
        };
        for name in scripts.keys() {
            if matches!(
                name.split(':').next(),
                Some("verify" | "test" | "check" | "lint" | "typecheck" | "build")
            ) && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b":_-.".contains(&b))
            {
                out.push(format!("{tool} run {name}"));
            }
        }
    }
    for (file, command) in [
        ("Cargo.toml", "cargo test"),
        ("go.mod", "go test ./..."),
        ("pyproject.toml", "python -m pytest"),
        ("Makefile", "make test"),
    ] {
        if root.join(file).is_file() {
            out.push(command.into());
        }
    }
    out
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
