//! The same controls render in the Mission sheet and both inline editors.
use super::{Form, date_time, days_of, draft::K_COUNT, target_project, when_words};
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
        body.push(self.sched_when_sentence(f, st.clock24, window, cx));
        let w = f.when();
        if !l.continuous
            && (f.editing_days
                || days_of(&w) != super::ALL_DAYS
                    && matches!(w, When::Week { .. } | When::Interval { .. }))
        {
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
        } else if !l.continuous
            && let Some(s) = saved
            && w.is_custom()
            && f.cron == s.schedule.cron
        {
            body.push(self.schedule_note(when_words(&f.cron, &s.when, st.clock24)));
        }
        body.push(self.schedule_label(local("Stop", "Detener", "停止")));
        if let Some(goal) = f.goal() {
            let mut rule = vec![
                local(
                    "Until goal (read-only)",
                    "Hasta el objetivo (solo lectura)",
                    "直到达标（只读）",
                )
                .to_owned(),
            ];
            if let Some(project) = &goal.project {
                rule.push(project.clone());
            }
            if let Some(n) = goal.max_runs {
                rule.push(i18n::fill(
                    local(
                        "Limit of {n} runs",
                        "Límite de {n} ejecuciones",
                        "最多运行 {n} 次",
                    ),
                    &[("n", &n.to_string())],
                ));
            }
            body.push(self.schedule_note(rule.join(" · ")));
            return body;
        }
        if !l.continuous {
            let options = [
                (
                    "keep",
                    false,
                    local("Keep running", "Sin límite", "持续运行"),
                ),
                ("count", true, local("Run count", "Ejecuciones", "运行次数")),
            ];
            body.push(
                self.schedule_sentence(
                    options
                        .into_iter()
                        .map(|(id, counted, label)| {
                            self.schedule_toggle(
                                id,
                                label,
                                l.counted == counted,
                                cx,
                                move |this, _| {
                                    if let Some(f) = this.ledger.editor.form.as_mut() {
                                        f.limits.counted = counted;
                                        f.save_error = None;
                                    }
                                },
                            )
                        })
                        .collect(),
                ),
            );
        }
        if l.limited() {
            let mut parts = Vec::new();
            let after = local("Stop after", "Detener tras", "运行上限");
            parts.push(div().child(after).into_any_element());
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
        let remaining = f.run_limit().ok().flatten().map(|n| (n - count).max(0));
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
        let count_error = f.run_limit().err();
        let save = self.schedule_btn(
            "sched-save".into(),
            local("Save", "Guardar", "保存"),
            Btn::Go,
            !f.making && count_error.is_none() && self.schedule_source().is_some(),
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
        if let Some(e) = count_error.as_ref().or(f.save_error.as_ref()) {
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
