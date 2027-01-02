//! The Schedules tab before a schedule opens: a header row for each owner,
//! then two lines for each schedule, with the next run in a fixed column.
use super::{cadence, watch};
use crate::{
    Workspace,
    i18n::{self, tr},
};
use gpui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, base::Button, div, phi, prelude::*,
    px, rgb,
};
use skiff_client::schedule::{Summary, cron};

/// The height of an owner's header row.
pub(crate) const HEAD: f32 = 40.;
/// The height of a schedule's two lines.
pub(crate) const ROW: f32 = 44.;
/// The width of the next run's column, without the menu button.
const NEXT: f32 = 76.;
/// A run within this many minutes shows as "in N min".
const SOON: i64 = 60;

/// When a schedule runs next, to sort by: a run that is open or a
/// continuous schedule first, then by the next time, then the ones that do
/// not run: paused, stopped, or with no next time.
pub(crate) fn next_key(s: &Summary) -> (u8, String) {
    let sc = &s.schedule;
    if sc.paused_at.is_some() || sc.stop_reason.is_some() {
        return (2, String::new());
    }
    if s.open || sc.continuous {
        return (0, String::new());
    }
    match &sc.next_at {
        Some(at) => (1, at.clone()),
        None => (2, String::new()),
    }
}

/// The next run's two lines: "in 3 min", or the time with its day under it.
fn next_words(s: &Summary, c24: bool) -> (String, String) {
    let sc = &s.schedule;
    match sc.stop_reason.as_deref() {
        Some("goal" | "limit") => return (tr("gpui.completed").to_owned(), String::new()),
        Some(_) => return (tr("gpui.stopped").to_owned(), String::new()),
        None if sc.paused_at.is_some() => {
            return (tr("schedules.statePaused").to_owned(), String::new());
        }
        None => {}
    }
    if sc.continuous {
        let word = if s.open {
            tr("gpui.afterRun")
        } else {
            tr("schedules.now")
        };
        return (word.to_owned(), String::new());
    }
    let Some(t) = sc.next_at.as_deref().and_then(cron::parse_utc) else {
        return ("—".to_owned(), String::new());
    };
    let now = watch::now();
    if t - now < SOON * 60 {
        let at = sc.next_at.as_deref().unwrap_or_default();
        return (
            crate::ledger::countdown(at).unwrap_or_default(),
            String::new(),
        );
    }
    let time = watch::clock_of(t, c24).unwrap_or_default();
    let day = match (watch::local_day(t), watch::local_day(now)) {
        (Some((d, _)), Some((today, _))) if d == today => tr("gpui.todayWord").to_owned(),
        (Some((d, _)), Some((today, _))) if d == today + 1 => tr("gpui.tomorrowWord").to_owned(),
        (Some((d, wday)), Some((today, _))) if d - today < 7 => {
            i18n::weekday(wday, false).to_owned()
        }
        _ => watch::day_words(t),
    };
    (time, day)
}

impl Workspace {
    /// An owner's header row: the face and the name.
    pub(crate) fn schedule_owner_head(&self, owner: &str, count: usize) -> AnyElement {
        let t = self.tokens;
        let (name, life) = self.schedule_lane(owner);
        let face = self.face_as((owner != "grand").then_some(owner), 24., life);
        div()
            .id(SharedString::from(format!("lg-lane:{owner}")))
            .role(gpui::Role::Heading)
            .aria_label(format!(
                "{name} · {}",
                i18n::tn("schedules.count", count, &[])
            ))
            .h(px(HEAD))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16.))
            .pr(px(16.))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(div().flex_none().child(face))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .child(name),
            )
            .into_any_element()
    }

    /// A schedule's two lines: its name, then its frequency and run count.
    /// The next run has a column of its own at the right, never cut.
    pub(crate) fn schedule_list_row(
        &self,
        s: &Summary,
        lit: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.tokens;
        let sc = &s.schedule;
        let c24 = !crate::timeset::hour12();
        let (_, _, icon) = self.series_parts(s);
        let waiting = icon == "bell";
        let paused = sc.paused_at.is_some();
        // A dot before a running schedule, a red mark when the last run failed.
        let mark = if s.open {
            Some(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .bg(rgb(t.working))
                    .into_any_element(),
            )
        } else if s.last == Some("failed")
            || matches!(sc.stop_reason.as_deref(), Some("failures" | "error"))
        {
            Some(self.series_icon("failed", t.error_text))
        } else {
            None
        };
        // The run count stays whole: a long frequency is cut before it.
        let count = sc.max_runs.map(|max| {
            format!(
                " · {}",
                i18n::fill(
                    tr("gpui.countOf"),
                    &[("n", &sc.run_count.to_string()), ("max", &max.to_string())],
                )
            )
        });
        let (next, day) = next_words(s, c24);
        let uid = sc.uid.clone();
        let menu = uid.clone();
        let name = self.tip(
            div()
                .id(SharedString::from(format!("lg-sc-name:{uid}")))
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .text_color(rgb(if waiting { t.waiting_text } else { t.text }))
                .child(sc.name.clone()),
            sc.name.clone(),
        );
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(name)
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(div().min_w_0().truncate().child(cadence(s, c24)))
                    .children(count.map(|c| div().flex_none().child(c))),
            );
        let primary = Button::new("lg-edit")
            .focusable(false)
            .accessibility_label(format!("{} {}", tr("schedules.edit"), sc.name))
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(6.))
            .pl(px(28.))
            .line_height(phi())
            .justify_start()
            .overflow_hidden()
            .whitespace_nowrap()
            .opacity(if paused { 0.6 } else { 1. })
            .child(
                div()
                    .w(px(12.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(mark),
            )
            .child(words)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show_series(Some(uid.clone()), cx);
                cx.notify();
            }));
        // The next run, and the menu button that shows over it on hover.
        let group = SharedString::from(format!("lg-sc-next:{}", sc.uid));
        let next_col = div()
            .id(SharedString::from(format!("lg-sc-next:{}", sc.uid)))
            .group(group.clone())
            .relative()
            .h_full()
            .w(px(NEXT + 12.))
            .flex_none()
            .flex()
            .flex_col()
            .justify_center()
            .items_end()
            .pr(px(12.))
            .whitespace_nowrap()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .group_hover(group.clone(), |s| s.invisible())
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(if paused { t.text_3 } else { t.text_2 }))
                            .child(next),
                    )
                    .when(!day.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(t.text_3))
                                .child(day),
                        )
                    }),
            )
            .child(
                div()
                    .absolute()
                    .right(px(12.))
                    .top(px((ROW - 24.) / 2.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .child(self.series_more(&sc.uid, true, cx)),
            );
        div()
            .id(SharedString::from(format!("lg:sc:{}", sc.uid)))
            .relative()
            .h(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .when(waiting, |d| d.bg(rgb(t.waiting_bg)))
            .when(lit && !waiting, |d| d.bg(t.row_sel()))
            .when(!lit && !waiting, |d| d.hover(|s| s.bg(t.hover())))
            .child(primary)
            .child(next_col)
            .when(lit, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(rgb(t.sel_bar)),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    this.schedule_menu(&menu, e.position, true);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use skiff_client::schedule::Schedule;

    fn summary(next_at: Option<&str>, open: bool, paused: bool, continuous: bool) -> Summary {
        Summary {
            schedule: Schedule {
                id: 0,
                uid: String::new(),
                name: String::new(),
                cron: String::new(),
                continuous,
                max_runs: None,
                goal_check: None,
                run_count: 0,
                stop_reason: None,
                last_check: None,
                report: true,
                command: None,
                timeout: None,
                gate: None,
                target: None,
                project: None,
                task_type: None,
                pane: None,
                owner: None,
                paused_at: paused.then(String::new),
                created_at: String::new(),
                next_at: next_at.map(str::to_owned),
                skipped: 0,
                last_skip_at: None,
            },
            when: String::new(),
            custom: false,
            next: None,
            last: None,
            open,
            prompt_file: String::new(),
            prompt: None,
            runs: Vec::new(),
        }
    }

    /// Schedules sort by their next run: open or continuous first, then the
    /// next time, then the paused ones.
    #[test]
    fn schedules_sort_by_next_run() {
        let later = summary(Some("2027-01-02T09:00:00Z"), false, false, false);
        let soon = summary(Some("2027-01-01T16:00:00Z"), false, false, false);
        let open = summary(Some("2027-01-03T09:00:00Z"), true, false, false);
        let paused = summary(Some("2027-01-01T15:00:00Z"), false, true, false);
        let mut list = [&paused, &later, &open, &soon];
        list.sort_by_key(|s| next_key(s));
        let order: Vec<_> = list.iter().map(|s| next_key(s)).collect();
        assert_eq!(
            order,
            vec![
                next_key(&open),
                next_key(&soon),
                next_key(&later),
                next_key(&paused)
            ]
        );
        assert_eq!(next_key(&open).0, 0);
        assert_eq!(next_key(&paused).0, 2);
    }
}
