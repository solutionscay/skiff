//! Settings › Hosts, as `appearance/hostList.ts` draws it with no SSH Host:
//! the column heads, the row of this computer, then "No servers yet.".
//! This client has only the local Host, so the page has nothing to load.
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb, svg,
};

use crate::{Workspace, icons};

/// A column of the Hosts table: a fixed width in px, or a share of the room
/// that is left with its smallest width.
#[derive(Clone, Copy)]
enum Track {
    W(f32),
    Fr(f32, f32),
}

/// `.set-table.g-hosts`: the mark, Name, Server, Skiff, Auto update, State, the menu.
const TRACKS: [Track; 7] = [
    Track::W(40.),
    Track::Fr(1., 160.),
    Track::Fr(1.4, 0.),
    Track::W(170.),
    Track::W(110.),
    Track::W(148.),
    Track::W(40.),
];

impl Workspace {
    /// A 40px row on the Hosts columns. One cell for each column, in order.
    fn hosts_row(&self, cells: Vec<AnyElement>) -> Div {
        let t = self.tokens;
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(rgb(t.rule))
            .text_size(px(13.))
            .children(
                cells
                    .into_iter()
                    .zip(TRACKS)
                    .enumerate()
                    .map(|(i, (cell, track))| {
                        let d = div()
                            .h_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .overflow_hidden();
                        let d = match track {
                            Track::W(w) => d.w(px(w)).flex_none(),
                            Track::Fr(share, least) => {
                                let mut d = d.flex_1().min_w(px(least));
                                d.style().flex_grow = Some(share);
                                d
                            }
                        };
                        d.when(i > 0, |d| d.border_l_1().border_color(rgb(t.rule)))
                            .child(cell)
                    }),
            )
    }

    /// The page reads its data. This computer's row needs none.
    pub fn open_hosts(&mut self, _shown: bool, _cx: &mut Context<Self>) {}

    /// The page has no field.
    pub fn commit_hosts(&mut self, _key: &str, _text: &str, _cx: &mut Context<Self>) {}

    /// The page has no picker.
    pub fn pick_hosts(&mut self, _key: &str, _value: &str, _cx: &mut Context<Self>) {}

    /// The known Hosts and this computer.
    pub fn count_hosts(&self) -> String {
        "1".to_owned()
    }

    /// The page: its head, the column heads, this computer's row, then the empty line.
    pub fn page_hosts(&self, _window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.tokens;
        let head =
            |words: &'static str| div().px(px(12.)).truncate().child(words).into_any_element();
        let none = || div().into_any_element();
        let cols = self
            .hosts_row(vec![
                none(),
                head("Name"),
                head("Server"),
                head("Skiff"),
                head("Auto update"),
                head("State"),
                none(),
            ])
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(t.text_3))
            .into_any_element();

        // This computer is the Host that this window shows: it has the mark.
        let lead = div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                svg()
                    .path(icons::path("indicators-check"))
                    .size(px(14.))
                    .flex_none()
                    .text_color(rgb(t.text)),
            )
            .into_any_element();
        let name = div()
            .px(px(12.))
            .truncate()
            .font_weight(FontWeight::MEDIUM)
            .child(if self.host.is_empty() {
                "This computer".to_owned()
            } else {
                format!("This computer ({})", self.host)
            })
            .into_any_element();
        // The version of this app.
        let skiff = div()
            .px(px(12.))
            .truncate()
            .font_family("JetBrains Mono")
            .text_size(px(12.))
            .text_color(rgb(t.text_2))
            .child(skiff_client::skipper::CLI_VERSION)
            .into_any_element();
        let state = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .text_size(px(12.))
            .child(div().size(px(8.)).flex_none().bg(rgb(t.ok)))
            .child("Connected")
            .into_any_element();
        let row = self
            .hosts_row(vec![lead, name, none(), skiff, none(), state, none()])
            .into_any_element();

        vec![
            self.set_head("Hosts", Vec::new(), cx),
            cols,
            row,
            self.set_note("No servers yet."),
        ]
    }
}
