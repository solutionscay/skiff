//! The same controls render in the Mission sheet and both inline editors.
use super::{
    Form, choice, date_time, days_of,
    draft::{K_CHECK, K_COUNT, Mode},
    target_project, when_words,
};
use crate::{
    Workspace,
    i18n::{self, local, tr},
    ledger::Stop,
    settings::kit::Btn,
};
use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};
use skiff_client::schedule::{Summary, When, cron::WEEK};

impl Workspace {
    pub(crate) fn dismiss_schedule_sheet(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(f) = &self.ledger.editor.form else {
            return false;
        };
        if f.making {
            return true;
        }
        let uid = f.uid.clone();
        if !self.mission.open && self.settings.is_none() && self.ledger_shown() {
            self.back_series();
            let st = &mut self.ledger.editor;
            st.drafts.remove(&(st.socket.clone(), uid));
        } else {
            self.ledger.editor.form = None;
            self.inputs_clear("set.schedules.");
        }
        self.ledger.editor.prompt_read += 1;
        self.ledger.editor.begin_controls();
        cx.notify();
        true
    }

    pub(crate) fn mission_schedule_sheet(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let st = &self.ledger.editor;
        let f = st.form.as_ref()?;
        st.begin_controls();
        let t = self.tokens;
        let saved = st
            .list
            .iter()
            .find(|s| Some(&s.schedule.uid) == f.uid.as_ref());
        let mut header = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(16.))
            .py(px(8.))
            .border_b_1()
            .border_color(rgb(t.rule));
        if let Some(s) = saved {
            header = header
                .children(self.schedule_tag(target_project(s)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s.schedule.name.clone()),
                )
                .children(self.schedule_acts(s, st, cx));
        } else {
            header = header
                .font_weight(FontWeight::SEMIBOLD)
                .child(tr("schedules.new"));
        }
        let mut content = div()
            .id("mission-schedule-fields")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&f.scroll)
            .flex()
            .flex_col();
        if let Some(s) = saved {
            content = content.child(
                div()
                    .flex_none()
                    .px(px(16.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(self.series_state(s))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(t.text_3))
                            .child(super::run_progress(s)),
                    )
                    .when_some(self.schedule_open_pick(s), |row, (label, pick)| {
                        let open = self.schedule_button(
                            format!("sched-open:{}", s.schedule.uid),
                            label,
                            Btn::Std,
                            !f.making,
                            cx,
                            move |this, cx| this.pick_mission_schedule(pick.clone(), cx),
                        );
                        row.flex_wrap()
                            .child(div().flex_1())
                            .child(open.when(!f.making, |d| d.children(self.sheet_marker())))
                    }),
            );
            if st.failed_uid == f.uid
                && let Some(error) = &st.error
            {
                content = content.child(self.schedule_err(error));
            }
        }
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(rgb(t.bg_panel))
                .text_color(rgb(t.text))
                .text_size(px(13.))
                .child(header)
                .child(content.child(self.schedule_body(window, cx)))
                .child(self.schedule_footer(f, cx))
                .into_any_element(),
        )
    }

    fn schedule_toggle(
        &self,
        id: &str,
        label: &str,
        selected: bool,
        cx: &Context<Self>,
        press: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = self.tokens;
        self.schedule_button(
            format!("sched-toggle:{id}"),
            label,
            Btn::Std,
            !self.ledger.editor.making(),
            cx,
            press,
        )
        .when(!self.ledger.editor.making(), |d| {
            d.children(self.sheet_marker())
        })
        .selected(selected)
        .accessibility_label(label.to_owned())
        .px(px(8.))
        .text_size(px(12.))
        .when(selected, |b| {
            b.bg(t.row_sel())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
        })
        .when(!selected, |b| b.bg(t.btn_fill()).text_color(rgb(t.text_3)))
        .hover(|h| h.bg(t.hover()))
        .into_any_element()
    }

    pub(super) fn schedule_rules(
        &self,
        f: &Form,
        saved: Option<&Summary>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let l = &f.limits;
        let st = &self.ledger.editor;
        let mut body = vec![self.schedule_label(tr("schedules.when"))];
        let mut timer = Vec::new();
        for (value, label) in [
            (false, local("Timer", "Temporizador", "定时")),
            (true, local("Continuous", "Continuo", "连续")),
        ] {
            timer.push(self.schedule_toggle(
                if value { "continuous" } else { "timer" },
                label,
                l.continuous == value,
                cx,
                move |this, cx| {
                    if let Some(f) = this.ledger.editor.form.as_mut() {
                        f.limits.continuous = value;
                        f.save_error = None;
                        this.refresh_schedule_preview(cx);
                    }
                },
            ));
        }
        body.push(self.schedule_sentence(timer));
        if !l.continuous {
            body.push(
                div()
                    .flex_none()
                    .mt(px(8.))
                    .child(self.sched_when_sentence(f, st.clock24, window, cx))
                    .into_any_element(),
            );
            let w = f.when();
            if !matches!(w, When::Custom(_) | When::Month { .. }) {
                let mask = days_of(&w);
                let days = WEEK
                    .iter()
                    .map(|&(day, _, _)| {
                        self.schedule_toggle(
                            &format!("day-{day}"),
                            i18n::weekday(day as usize, false),
                            mask & (1 << day) != 0,
                            cx,
                            move |this, cx| {
                                this.pick_schedules("set.schedules.days", &day.to_string(), cx)
                            },
                        )
                    })
                    .collect();
                body.push(
                    div()
                        .flex_none()
                        .mt(px(8.))
                        .child(self.schedule_sentence(days))
                        .into_any_element(),
                );
            } else if let Some(s) = saved
                && w.is_custom()
                && f.cron == s.schedule.cron
            {
                body.push(self.schedule_note(when_words(&f.cron, &s.when, st.clock24)));
            }
        }
        body.push(self.schedule_label(local("Stop", "Detener", "停止")));
        let modes = [
            (
                "keep",
                Mode::Keep,
                local("Keep running", "Sin límite", "持续运行"),
            ),
            (
                "count",
                Mode::Count,
                local("Run count", "Ejecuciones", "运行次数"),
            ),
            (
                "goal",
                Mode::Goal,
                local("Until goal", "Hasta el objetivo", "直到达标"),
            ),
        ];
        body.push(
            self.schedule_sentence(
                modes
                    .into_iter()
                    .map(|(id, mode, label)| {
                        self.schedule_toggle(id, label, l.mode == mode, cx, move |this, cx| {
                            if let Some(f) = this.ledger.editor.form.as_mut() {
                                f.limits.mode = mode;
                                f.save_error = None;
                                this.detect_schedule_checks(cx);
                            }
                        })
                    })
                    .collect(),
            ),
        );
        if l.mode == Mode::Goal {
            let project = f.check_project();
            let mut row = Vec::new();
            if f.fixed_project().is_none() {
                let projects = self
                    .projects
                    .iter()
                    .filter(|p| !p.closed)
                    .map(|p| {
                        choice(
                            "set.schedules.check-project",
                            p.name.clone(),
                            p.name.clone(),
                            p.name == project,
                        )
                    })
                    .collect();
                row.push(
                    self.schedule_pk(
                        "check-project",
                        tr("schedules.project"),
                        if project.is_empty() {
                            tr("schedules.project")
                        } else {
                            project
                        }
                        .into(),
                        projects,
                        cx,
                    ),
                );
            } else {
                row.push(
                    div()
                        .max_w_full()
                        .truncate()
                        .child(project.to_owned())
                        .into_any_element(),
                );
            }
            let title = local("Check exits 0", "Código de salida 0", "检查退出码为 0");
            let mut checks = st.checks.get(project).cloned().unwrap_or_default();
            for s in &st.list {
                if s.schedule.project.as_deref() == Some(project) {
                    for cmd in [&s.schedule.goal_check, &s.schedule.command]
                        .into_iter()
                        .flatten()
                    {
                        if !checks.contains(cmd) {
                            checks.push(cmd.clone());
                        }
                    }
                }
            }
            for cmd in [
                "npm test",
                "pnpm test",
                "cargo test",
                "go test ./...",
                "python -m pytest",
                "make test",
            ] {
                if !checks.iter().any(|c| c == cmd) {
                    checks.push(cmd.into());
                }
            }
            let choices = checks
                .into_iter()
                .map(|cmd| {
                    choice(
                        "set.schedules.check",
                        cmd.clone(),
                        cmd.clone(),
                        l.check == cmd,
                    )
                })
                .collect();
            row.push(self.schedule_pk("check", title, title.into(), choices, cx));
            body.push(
                div()
                    .mt(px(8.))
                    .flex_none()
                    .child(self.schedule_sentence(row))
                    .into_any_element(),
            );
            if self.settings.is_none() {
                st.stop(Stop::Field(K_CHECK));
            }
            body.push(
                div()
                    .h(px(40.))
                    .flex_none()
                    .relative()
                    .children(self.sheet_marker())
                    .child(self.set_field(K_CHECK, tr("schedules.command"), true, window, cx))
                    .into_any_element(),
            );
            if let Some(s) = saved
                && let Some(last) = &s.schedule.last_check
            {
                body.push(self.schedule_note(format!(
                    "{} · {last}",
                    local("Last check", "Última comprobación", "上次检查")
                )));
            }
        }
        if l.mode != Mode::Keep {
            let mut parts = Vec::new();
            let after = local("Stop after", "Detener tras", "运行上限");
            if l.mode == Mode::Goal {
                let route = self.hosts.generation;
                let toggle: super::Press = std::rc::Rc::new(move |this, cx| {
                    if this.hosts.generation == route
                        && let Some(f) = &mut this.ledger.editor.form
                        && !f.making
                    {
                        f.limits.capped = !f.limits.capped;
                        f.save_error = None;
                        cx.notify();
                    }
                });
                let lit = self.settings.is_none() && self.stop_on(st.control(toggle.clone()));
                let switch = self
                    .set_switch(
                        "sched-cap",
                        l.capped,
                        Some(Box::new(move |this, _, cx| toggle(this, cx))),
                        cx,
                    )
                    .children(self.sheet_marker())
                    .accessibility_label(after)
                    .when(lit, |d| d.border_1().border_color(rgb(self.tokens.text_3)));
                parts.push(div().w(px(40.)).h(px(40.)).child(switch).into_any_element());
            }
            parts.push(div().child(after).into_any_element());
            if l.limited() {
                if self.settings.is_none() {
                    st.stop(Stop::Field(K_COUNT));
                }
                parts.push(
                    div()
                        .w(px(96.))
                        .h(px(40.))
                        .relative()
                        .children(self.sheet_marker())
                        .child(self.set_field(K_COUNT, "", true, window, cx))
                        .into_any_element(),
                );
                parts.push(
                    div()
                        .child(local("runs", "ejecuciones", "次"))
                        .into_any_element(),
                );
            }
            body.push(
                div()
                    .mt(px(8.))
                    .flex_none()
                    .child(self.schedule_sentence(parts))
                    .into_any_element(),
            );
        }
        body
    }

    fn schedule_preview(&self, f: &Form) -> String {
        let st = &self.ledger.editor;
        let count = st
            .list
            .iter()
            .find(|s| Some(&s.schedule.uid) == f.uid.as_ref())
            .map_or(0, |s| s.schedule.run_count);
        let remaining = f.limits.cap().ok().flatten().map(|n| (n - count).max(0));
        let mut parts = Vec::new();
        if remaining != Some(0) {
            if f.limits.continuous {
                parts.push(
                    local(
                        "Next run after completion",
                        "Siguiente ejecución al terminar",
                        "完成后再次运行",
                    )
                    .into(),
                );
            } else if let Some(preview) = &f.preview {
                let times = preview
                    .runs
                    .iter()
                    .take(remaining.unwrap_or(3).min(3) as usize)
                    .filter_map(|utc| date_time(utc, st.clock24))
                    .collect::<Vec<_>>();
                if !times.is_empty() {
                    let title = tr("schedules.colNextRun");
                    parts.push(format!("{title}  {}", times.join(" · ")));
                }
            }
        }
        if let Some(n) = remaining {
            parts.push(i18n::fill(
                local("{n} left", "Quedan {n}", "剩余 {n} 次"),
                &[("n", &n.to_string())],
            ));
        }
        if f.limits.mode == Mode::Goal {
            parts.push(
                local(
                    "Stops when the check passes",
                    "Se detiene al pasar la comprobación",
                    "检查通过后停止",
                )
                .into(),
            );
        }
        parts.join(" · ")
    }

    pub(super) fn schedule_footer(&self, f: &Form, cx: &Context<Self>) -> AnyElement {
        let cancel = self.schedule_btn(
            "sched-cancel".into(),
            local("Cancel", "Cancelar", "取消"),
            Btn::Std,
            !f.making,
            cx,
            |this, cx| {
                this.dismiss_schedule_sheet(cx);
            },
        );
        let save = self.schedule_btn(
            "sched-save".into(),
            local("Save", "Guardar", "保存"),
            Btn::Go,
            !f.making && self.schedule_source().is_some(),
            cx,
            Self::save_schedule,
        );
        let mut footer = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .py(px(10.))
            .mt(px(8.))
            .border_t_1()
            .border_color(rgb(self.tokens.rule))
            .when(self.mission.open, |d| d.px(px(16.)));
        if let Some(e) = &f.save_error {
            footer = footer.child(self.schedule_err(e));
        } else {
            footer = footer.child(self.schedule_note(self.schedule_preview(f)));
        }
        footer
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(cancel)
                    .child(save),
            )
            .into_any_element()
    }
}
