//! The name column of the schedules: a Skipper's head, then a row for each
//! schedule. Mission control's lanes and the Ledger's Schedules tab draw it
//! from here.
use crate::{Workspace, face::motion::Life, i18n};
use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px, rgb};
use skiff_client::schedule::Summary;
use std::cmp::Ordering;

impl Workspace {
    /// A head's height: Admiral's face is 40px, a Skipper's 36px.
    pub(crate) fn lane_head_height(owner: &str) -> f32 {
        if owner == "grand" {
            56.
        } else {
            crate::mission::recorder::LANE_HEAD
        }
    }

    /// Admiral first, then the Skippers by name.
    pub(crate) fn lane_order(a: (&str, &str), b: (&str, &str)) -> Ordering {
        (a.0 != "grand")
            .cmp(&(b.0 != "grand"))
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
            .then_with(|| a.0.cmp(b.0))
    }

    /// The lane of a schedule: the Skipper that runs it, else the Skipper of
    /// its project, else Admiral.
    pub(crate) fn schedule_owner(s: &Summary) -> &str {
        let s = &s.schedule;
        if s.target.as_deref() == Some("skipper") {
            s.owner.as_deref().unwrap_or("grand")
        } else {
            s.project.as_deref().unwrap_or("grand")
        }
    }

    /// A lane's name, and whether its Skipper has a session.
    pub(crate) fn schedule_lane(&self, owner: &str) -> (String, Life) {
        if owner == "grand" {
            let state = self
                .screens
                .iter()
                .find(|s| s.info.coordinator)
                .map(|s| s.info.state);
            (self.main_name.clone(), Life::of_session(state))
        } else {
            let state = self.skipper_of(owner).map(|i| self.screens[i].info.state);
            (
                owner.strip_prefix("fleet:").unwrap_or(owner).to_owned(),
                Life::of_session(state),
            )
        }
    }

    /// The face at a head. The project faces are 36px: they stand in the
    /// 40px of Admiral's.
    pub(crate) fn lane_face(&self, owner: &str, life: Life) -> AnyElement {
        let admiral = owner == "grand";
        let face = if admiral {
            self.face_as(None, 40., life)
        } else {
            self.face_as(Some(owner), 36., life)
        };
        div()
            .flex_none()
            .mx(px(if admiral { 0. } else { 2. }))
            .child(face)
            .into_any_element()
    }

    /// A head's two lines: the Skipper's name, then `second`.
    pub(crate) fn lane_words(&self, name: &str, waiting: bool, second: Div) -> Div {
        let t = self.tokens;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if waiting { t.waiting_text } else { t.text }))
                    .child(name.to_owned()),
            )
            .child(
                second
                    .text_size(px(13.))
                    .line_height(px(17.))
                    .text_color(rgb(t.text_3)),
            )
    }

    /// The second line of a Skipper with one schedule: "name · cadence".
    pub(crate) fn lane_single(
        &self,
        mark: Option<AnyElement>,
        name: &str,
        cadence: &str,
        dim: f32,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .opacity(dim)
            .children(mark.map(|m| div().flex_none().mr(px(6.)).child(m)))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(self.tokens.text_2))
                    .child(name.to_owned()),
            )
            .child(div().min_w_0().truncate().child(format!(" · {cadence}")))
    }

    /// The second line of a Skipper with more than one schedule: the count.
    pub(crate) fn lane_count(&self, count: usize) -> Div {
        div().child(i18n::tn("schedules.count", count, &[]))
    }

    /// A schedule's row under a head: the name at the left, the cadence at the right.
    pub(crate) fn lane_row_words(
        &self,
        mark: Option<AnyElement>,
        name: &str,
        cadence: &str,
        waiting: bool,
        dim: f32,
    ) -> Div {
        let t = self.tokens;
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(12.))
            .opacity(dim)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .flex_1()
                    .min_w_0()
                    .children(mark.map(|m| div().flex_none().child(m)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(if waiting { t.waiting_text } else { t.text_2 }))
                            .child(name.to_owned()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(190.))
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(t.text_3))
                    .child(cadence.to_owned()),
            )
    }
}
