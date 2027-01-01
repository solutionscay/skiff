//! The inner edges of the side panel and the Ledger: a drag sets the
//! panel's width, a double click sets its default width again.
use std::rc::Rc;

use gpui::{
    App, AppContext, Axis, ClickEvent, Context, DragMoveEvent, IntoElement, Render, StatefulInteractiveElement, Styled, Window,
    base::{HandleEdge, ResizeHandle, ResizeHandleContext, resize_handle},
    div, prelude::FluentBuilder, px, rgb,
};

use crate::{Workspace, ledger, store};

/// The side panel's default width, and the least width it takes.
pub const SIDE: f32 = 284.;
/// The share of the window that a panel takes at most.
const SHARE: f32 = 0.35;
const SIDE_KEY: &str = "skiff.sideWidth";
pub(crate) const LEDGER_KEY: &str = "skiff.ledgerWidth";

/// The edge that a drag moves. It is also the drag's payload.
#[derive(Clone, Copy, PartialEq)]
pub enum Edge {
    Side,
    Ledger,
}

impl Render for Edge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// A saved width, or `default`.
pub fn saved(key: &str, default: f32) -> f32 {
    store::get(key)
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|w| w.is_finite() && *w > 0.)
        .unwrap_or(default)
}

pub fn saved_side() -> f32 {
    saved(SIDE_KEY, SIDE)
}

/// The width a panel takes: the wanted width, at most the window's share
/// (never under the default) and the room the panes leave, at least `least`.
pub fn fit(want: f32, least: f32, default: f32, window: f32, room: f32) -> f32 {
    want.min((SHARE * window).max(default)).min(room).max(least)
}

impl Workspace {
    /// The side panel's width in a window `window` px wide. The panes keep
    /// their least width, and an open Ledger keeps its own.
    pub(crate) fn side_fit(&self, want: f32, window: f32) -> f32 {
        let ledger = match (self.ledger_shown(), self.ledger_railed()) {
            (false, _) => 0.,
            (true, true) => ledger::RAIL,
            (true, false) => ledger::LEAST,
        };
        fit(want, SIDE, SIDE, window, window - ledger::PANES - ledger)
    }

    /// The side panel's width on screen: none in focus mode and maximize.
    pub(crate) fn side_width(&self) -> f32 {
        if self.modes_on() { 0. } else { self.side.get() }
    }

    /// The handle on an inner edge, with the column-resize cursor.
    pub(crate) fn edge_handle(&self, edge: Edge, cx: &Context<Self>) -> ResizeHandle<Edge, Edge> {
        let line = self.tokens.text_dim;
        let id = match edge {
            Edge::Side => "side-edge",
            Edge::Ledger => "ledger-edge",
        };
        let at = match edge {
            Edge::Side => HandleEdge::Trailing,
            Edge::Ledger => HandleEdge::Leading,
        };
        // The panel's own border is the line at rest. A drag lights it, as a pane divider.
        let look = Rc::new(move |h: &ResizeHandleContext, _: &mut Window, _: &mut App| {
            Some(
                div()
                    .flex_none()
                    .w(px(1.))
                    .h_full()
                    .when(h.is_active(), |d| d.bg(rgb(line)))
                    .into_any_element(),
            )
        });
        resize_handle::<Edge, Edge>(id, Axis::Horizontal)
            .inside(at)
            .with_appearance(look)
            .on_drag(edge, |e, _, _, cx| cx.new(|_| *e))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.click_count() == 2 {
                    this.reset_edge(edge);
                    cx.notify();
                }
            }))
    }

    /// A drag of `edge` over the panel's box: the pointer sets the width.
    /// The side panel starts at the box's left, the Ledger ends at its right.
    pub(crate) fn drag_edge(&mut self, edge: Edge, e: &DragMoveEvent<Edge>, window: &Window, cx: &mut Context<Self>) {
        if *e.drag(cx) != edge {
            return;
        }
        let wide = f32::from(window.viewport_size().width);
        let x = f32::from(e.event.position.x);
        match edge {
            Edge::Side => {
                let w = self.side_fit(x - f32::from(e.bounds.left()), wide).round();
                self.side_want = w;
                store::queue(SIDE_KEY.into(), Some(format!("{w}")));
            }
            Edge::Ledger => {
                let w = (f32::from(e.bounds.right()) - x).round();
                let w = fit(w, ledger::LEAST, ledger::WIDTH, wide, self.ledger.room.get() - ledger::PANES);
                self.ledger.width = w;
                store::queue(LEDGER_KEY.into(), Some(format!("{w}")));
            }
        }
        cx.notify();
    }

    fn reset_edge(&mut self, edge: Edge) {
        match edge {
            Edge::Side => {
                self.side_want = SIDE;
                store::queue(SIDE_KEY.into(), None);
            }
            Edge::Ledger => {
                self.ledger.width = ledger::WIDTH;
                store::queue(LEDGER_KEY.into(), None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_the_limits() {
        // A wide window: the share caps the wanted width.
        assert_eq!(fit(900., SIDE, SIDE, 2000., 1400.), 700.);
        // The share never goes under the default.
        assert_eq!(fit(900., 260., 360., 800., 480.), 360.);
        // The panes keep their room before the share.
        assert_eq!(fit(500., 260., 360., 1400., 400.), 400.);
        // The least width wins over everything.
        assert_eq!(fit(100., SIDE, SIDE, 600., 100.), SIDE);
    }
}
