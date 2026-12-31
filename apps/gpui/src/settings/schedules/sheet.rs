//! The same controls render in the Mission sheet and the inline Ledger editor.
use super::{Form, date_time, days_of, draft::K_COUNT, target_project, when_words};
use crate::{
    Workspace,
    i18n::{self, local, tr},
    ledger::Stop,
    settings::kit::Btn,
};
use gpui::{
    AnyElement, Axis, Context, FocusHandle, FontWeight, Window,
    base::{Radio, RadioGroup, Toggle, ToggleGroup},
    div,
    prelude::*,
    px, rgb,
};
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
            self.inputs_clear(super::PREFIX);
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
        let mut header = self
            .mission_schedule_header()
            .gap(px(6.))
            .when(window.viewport_size().width < px(400.), |d| d.flex_wrap());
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
                    .min_h(px(40.))
                    .bg(rgb(t.head))
                    .py(px(5.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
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
                        row.child(div().flex_1())
                            .child(open.when(!f.making, |d| d.children(self.sheet_marker())))
                    }),
            );
            if st.failed_uid == f.uid
                && let Some(error) = &st.error
            {
                content = content.child(
                    div()
                        .flex_none()
                        .px(px(16.))
                        .child(self.schedule_err(error)),
                );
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
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(content.child(self.schedule_body(window, cx)))
                        .child(self.thin_scrollbar(&f.scroll)),
                )
                .child(self.schedule_footer(f, cx))
                .into_any_element(),
        )
    }

    // Each group has a single entry in the panel and sheet. Kit moves
    // focus between members without moving that entry.
    fn schedule_group(&self, id: &str, cx: &Context<Self>) -> Option<Stop> {
        if self.ledger.editor.making() {
            return None;
        }
        Some(self.ledger.editor.control(id, cx).0)
    }

    fn schedule_member(
        &self,
        id: &str,
        entry: bool,
        stop: Option<Stop>,
        cx: &Context<Self>,
    ) -> FocusHandle {
        let st = &self.ledger.editor;
        let handle = st.handle(id, cx);
        if let Some(stop) = stop {
            st.member(stop, &handle, entry);
        }
        handle
    }

    fn schedule_member_style<T: Styled + InteractiveElement + FluentBuilder>(
        &self,
        member: T,
        selected: bool,
        stop: Option<Stop>,
        cx: &Context<Self>,
    ) -> T {
        let t = self.tokens;
        member
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .h(px(28.))
            .px(px(8.))
            .rounded(px(6.))
            .text_size(px(12.))
            .whitespace_nowrap()
            .when(selected, |b| {
                b.bg(t.row_sel())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
            })
            .when(!selected, |b| b.bg(t.btn_fill()).text_color(rgb(t.text_3)))
            .when(!self.ledger.editor.making(), |b| {
                b.cursor_pointer().hover(|h| h.bg(t.hover()))
            })
            .when_some(stop, |b, stop| {
                b.focus_visible(|s| s.border_1().border_color(rgb(t.text_3)))
                    .map(|d| self.schedule_pointer(d, stop, cx))
            })
    }

    pub(super) fn schedule_rules(
        &self,
        f: &Form,
        saved: Option<&Summary>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let l = &f.limits;
        let draft = self.ledger.editor.prompt_read;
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
            let route = self.hosts.generation;
            let view = cx.entity();
            let entry = WEEK
                .iter()
                .find(|&&(day, _, _)| mask & (1 << day) != 0)
                .unwrap_or(&WEEK[0])
                .0;
            let stop = self.schedule_group("sched-days-group", cx);
            let days = WEEK.iter().map(|&(day, _, _)| {
                let id = format!("sched-day-{day}");
                let handle = self.schedule_member(&id, day == entry, stop, cx);
                let selected = mask & (1 << day) != 0;
                let view = view.clone();
                let toggle = Toggle::new(id)
                    .track_focus(&handle)
                    .pressed(selected)
                    .disabled(f.making)
                    .accessibility_label(i18n::weekday(day as usize, true))
                    .on_change(move |_, _, _, cx| {
                        view.update(cx, |this, cx| {
                            if this.hosts.generation == route
                                && this.ledger.editor.prompt_read == draft
                            {
                                this.pick_schedules("set.schedules.days", &day.to_string(), cx);
                            }
                        });
                    })
                    .child(i18n::weekday(day as usize, false));
                self.schedule_member_style(toggle, selected, stop, cx)
            });
            body.push(
                ToggleGroup::new("sched-days-group")
                    .aria_label(local("Days", "Días", "星期"))
                    .relative()
                    .flex_none()
                    .mt(px(8.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(stop.and_then(|_| self.sheet_marker()))
                    .children(days)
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
            let route = self.hosts.generation;
            let view = cx.entity();
            let stop = self.schedule_group("sched-stop", cx);
            let radios = options.into_iter().map(|(id, counted, label)| {
                let id = format!("sched-{id}");
                let selected = l.counted == counted;
                let handle = self.schedule_member(&id, selected, stop, cx);
                let view = view.clone();
                let radio = Radio::new(id)
                    .checked(selected)
                    .disabled(f.making)
                    .accessibility_label(label)
                    .track_focus(&handle)
                    .on_change(move |_, _, _, cx| {
                        view.update(cx, |this, cx| {
                            if this.hosts.generation == route
                                && this.ledger.editor.prompt_read == draft
                                && let Some(f) = this.ledger.editor.form.as_mut()
                                && !f.making
                                && !f.limits.continuous
                                && f.goal().is_none()
                            {
                                f.limits.counted = counted;
                                f.save_error = None;
                                cx.notify();
                            }
                        });
                    })
                    .child(label);
                self.schedule_member_style(radio, selected, stop, cx)
            });
            body.push(
                RadioGroup::new("sched-stop")
                    .axis(Axis::Horizontal)
                    .aria_label(local("Stop", "Detener", "停止"))
                    .relative()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .children(stop.and_then(|_| self.sheet_marker()))
                    .children(radios)
                    .into_any_element(),
            );
        }
        if l.limited() {
            let mut parts = Vec::new();
            let after = local("Stop after", "Detener tras", "运行上限");
            parts.push(div().child(after).into_any_element());
            // The shared editor binds K_COUNT to NumberInput and steps the original i64 text.
            if !f.making {
                st.stop(Stop::Field(K_COUNT));
            }
            parts.push(
                div()
                    .w(px(96.))
                    .h(px(40.))
                    .relative()
                    .when(!f.making, |d| d.children(self.sheet_marker()))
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

    /// The Ledger page's footer. It is outside the scroll of the fields,
    /// and after them in the tab order.
    pub(crate) fn ledger_schedule_footer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let f = self.ledger.editor.form.as_ref()?;
        Some(self.schedule_footer(f, cx))
    }

    pub(super) fn schedule_footer(&self, f: &Form, cx: &Context<Self>) -> AnyElement {
        let delete = f.uid.clone().map(|uid| {
            self.schedule_btn(
                "sched-delete".into(),
                tr("schedules.deleteDots"),
                Btn::Danger,
                !self.ledger.editor.busy(&uid) && self.schedule_source().is_some(),
                cx,
                move |this, _| this.sched_ask_delete(&uid),
            )
        });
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
            .when(!self.mission.open, |d| d.px(px(16.)).py(px(10.)))
            .border_t_1()
            .border_color(rgb(self.tokens.rule))
            .when(self.mission.open, |d| d.px(px(16.)).pb(px(8.)));
        if let Some(e) = count_error.as_ref().or(f.save_error.as_ref()) {
            footer = footer.child(self.schedule_err(e));
        } else {
            let preview = self.schedule_preview(f);
            if !preview.is_empty() {
                footer = footer.child(self.schedule_note(preview));
            } else if self.mission.open {
                footer = footer.pt(px(8.));
            }
        }
        footer
            .child(
                div().flex().flex_wrap().gap(px(8.)).children(delete).child(
                    div()
                        .flex()
                        .flex_auto()
                        .justify_end()
                        .gap(px(8.))
                        .child(cancel)
                        .child(save),
                ),
            )
            .into_any_element()
    }
}
