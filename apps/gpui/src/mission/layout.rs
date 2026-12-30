//! Mission control's graph, the pure part: its types, the keys' moves on the
//! board, the key map and the view math, as `workspace/missionLayout.ts` of
//! the desktop app has them. All lengths are in unzoomed px: the board
//! scales the whole world by the zoom.
use std::collections::{HashMap, HashSet};

#[derive(Clone, PartialEq)]
pub struct GPlan {
    pub uid: String,
    pub title: String,
    /// Its cards, in cluster order.
    pub cards: Vec<String>,
    pub done: usize,
}

/// A project cluster, or Other. `skipper`: its project Skipper's session id.
#[derive(Clone, PartialEq)]
pub struct GProject {
    /// `project:<name>`.
    pub key: String,
    pub skipper: Option<String>,
    pub cards: Vec<String>,
    pub plans: Vec<GPlan>,
}

#[derive(PartialEq)]
pub struct GFleet {
    /// `fleet:<name>`.
    pub key: String,
    pub skipper: Option<String>,
    pub projects: Vec<GProject>,
}

#[derive(Default, PartialEq)]
pub struct Graph {
    /// The Skiff agent's session id.
    pub admiral: Option<String>,
    pub fleets: Vec<GFleet>,
    /// The projects in no fleet, then Other when it has sessions.
    pub projects: Vec<GProject>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn mid(&self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

/// A project's column or a fleet's ground. `rule`: a line parts it from the column before it.
#[derive(Clone, Copy)]
pub struct Cluster {
    pub r: Rect,
    pub rule: bool,
}

pub struct PlanBox {
    pub r: Rect,
    pub plan: GPlan,
}

/// The surface behind a fleet's columns, or behind the projects in no fleet.
pub struct Ground {
    pub r: Rect,
    pub fleet: Option<String>,
}

/// The Skipper over a face or an agent, and the rail of an agent's own Skipper.
#[derive(Clone, Default)]
pub struct At {
    pub owner: Option<String>,
    /// The rail's owner and its top.
    pub rail: Option<(String, f32, f32)>,
}

#[derive(Default)]
pub struct Placed {
    /// Every card by id, in board order: sessions, Skippers and Admiral.
    pub cards: Vec<(String, Rect)>,
    /// Each project's column and each fleet's ground, by key.
    pub clusters: Vec<(String, Cluster)>,
    pub grounds: Vec<Ground>,
    pub plans: Vec<PlanBox>,
    /// Admiral's face and each Skipper's. A card not here is an agent's.
    pub faces: HashMap<String, Rect>,
    pub at: Vec<(String, At)>,
    /// The agents that show as one line.
    pub folded: HashSet<String>,
    /// The projects with nothing.
    pub strip: Option<Rect>,
    /// The size of a Skipper's face: a project's badge takes the same space.
    pub face: f32,
    /// From a column's top to the name under its face or badge.
    pub name: f32,
    /// The connectors outside the rails, as corner points by `from>to`.
    pub routes: HashMap<String, Vec<Pt>>,
    pub w: f32,
    pub h: f32,
}

impl Placed {
    pub fn card(&self, id: &str) -> Option<Rect> {
        self.cards.iter().find(|(k, _)| k == id).map(|(_, r)| *r)
    }

    pub fn cluster(&self, key: &str) -> Option<Cluster> {
        self.clusters.iter().find(|(k, _)| k == key).map(|(_, c)| *c)
    }

    pub fn at(&self, id: &str) -> Option<&At> {
        self.at.iter().find(|(k, _)| k == id).map(|(_, a)| a)
    }
}

// ---- The view: scroll and zoom ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const ZOOM_MIN: f32 = 0.4;
pub const ZOOM_MAX: f32 = 2.;

/// The view in its limits: a board that fits stands at the top, in the
/// middle; a bigger one stops at its edges. `w`, `h`: the board, unzoomed.
pub fn clamp_view(v: View, w: f32, h: f32, vw: f32, vh: f32) -> View {
    let x = if w * v.z <= vw {
        (vw - w * v.z) / 2.
    } else {
        v.x.max(vw - w * v.z).min(0.)
    };
    View {
        x,
        y: v.y.max(vh - h * v.z).min(0.),
        z: v.z,
    }
}

/// The zoom changed by `f` between its limits, with the board's point under (px, py) held there.
pub fn zoom_view(v: View, f: f32, px: f32, py: f32) -> View {
    let z = (v.z * f).clamp(ZOOM_MIN, ZOOM_MAX);
    View {
        x: px - (px - v.x) * z / v.z,
        y: py - (py - v.y) * z / v.z,
        z,
    }
}

/// The least scroll that shows all of `r`, `margin` px inside the viewport.
/// An `r` too big for it shows its start.
pub fn reveal(v: View, r: Rect, vw: f32, vh: f32, margin: f32) -> View {
    let axis = |at: f32, start: f32, len: f32, room: f32| {
        let a = start * v.z + at;
        let b = a + len * v.z;
        if a < margin || len * v.z > room - margin * 2. {
            at + margin - a
        } else if b > room - margin {
            at + room - margin - b
        } else {
            at
        }
    };
    View {
        x: axis(v.x, r.x, r.w, vw),
        y: axis(v.y, r.y, r.h, vh),
        z: v.z,
    }
}

/// Where a `w` × `h` tick for an off-screen `r` sits: at the edge of the
/// viewport, toward it. `None` when `r` shows at all.
pub fn edge_tick(v: View, r: Rect, vw: f32, vh: f32, w: f32, h: f32) -> Option<Pt> {
    let (sx, sy) = (r.x * v.z + v.x, r.y * v.z + v.y);
    let (sw, sh) = (r.w * v.z, r.h * v.z);
    if sx + sw > 0. && sx < vw && sy + sh > 0. && sy < vh {
        return None;
    }
    Some(Pt {
        x: (sx + sw / 2. - w / 2.).min(vw - w).max(0.),
        y: (sy + sh / 2. - h / 2.).min(vh - h).max(0.),
    })
}

// ---- The keys' moves on the board ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// The card an arrow lights: the nearest card in `dir` on the board. A card
/// counts when its near edge is past the middle of the lit card. Its score
/// is the gap along `dir` plus 3 × the gap across it. The gap across is
/// measured from `at`, the line that a run of moves keeps: the column for
/// Up/Down, the row for Left/Right. `None`: no card that way.
pub fn nav_move(cards: &[(String, Rect)], from: &str, dir: Dir, at: (f32, f32)) -> Option<String> {
    let a = cards.iter().find(|(k, _)| k == from)?.1;
    let v = matches!(dir, Dir::Up | Dir::Down);
    let s = if matches!(dir, Dir::Down | Dir::Right) {
        1.
    } else {
        -1.
    };
    let lo = |r: &Rect| if v { r.y } else { r.x };
    let hi = |r: &Rect| if v { r.y + r.h } else { r.x + r.w };
    let middle = if v { a.mid().1 } else { a.mid().0 };
    let line = if v { at.0 } else { at.1 };
    let mut best = None;
    let mut score = f32::INFINITY;
    for (id, b) in cards {
        let near = if s > 0. { lo(b) } else { hi(b) };
        if id == from || (near - middle) * s <= 0. {
            continue;
        }
        let along = ((near - if s > 0. { hi(&a) } else { lo(&a) }) * s).max(0.);
        let start = if v { b.x } else { b.y };
        let across = (start - line)
            .max(line - (start + if v { b.w } else { b.h }))
            .max(0.);
        if along + 3. * across < score {
            best = Some(id.clone());
            score = along + 3. * across;
        }
    }
    best
}

/// The card nearest the point `p`, center to point. `inside`: only cards in that box.
pub fn nav_nearest(cards: &[(String, Rect)], p: (f32, f32), inside: Option<Rect>) -> Option<String> {
    let mut best = None;
    let mut d = f32::INFINITY;
    for (id, r) in cards {
        if let Some(i) = inside
            && (r.x < i.x || r.y < i.y || r.x + r.w > i.x + i.w || r.y + r.h > i.y + i.h)
        {
            continue;
        }
        let (mx, my) = r.mid();
        let e = (mx - p.0).hypot(my - p.1);
        if e < d {
            best = Some(id.clone());
            d = e;
        }
    }
    best
}

// ---- Keys ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BoardCommand {
    Move(Dir),
    Go,
    GoAlt,
    GoMax,
    Fit,
    ZoomIn,
    ZoomOut,
    Close,
    ClearSearch,
    Search,
    NextWaiting,
    Panel,
    Menu,
    Settings,
    Usage,
    Skipper,
    View,
    PageBack,
    PageFwd,
    End,
}

/// The app action a key means on the board.
fn action_command(action: &str) -> Option<BoardCommand> {
    use BoardCommand as C;
    Some(match action {
        "palette" => C::Search,
        "mission-control" => C::Close,
        "maximize" => C::GoMax,
        "focus-mode" => C::View,
        "next-waiting" => C::NextWaiting,
        "ledger" => C::Panel,
        "project-menu" => C::Menu,
        "settings" => C::Settings,
        "usage" => C::Usage,
        "skiff-agent" => C::Skipper,
        "session-next" => C::Move(Dir::Down),
        "session-prev" => C::Move(Dir::Up),
        "list-project" => C::Move(Dir::Left),
        "list-back" => C::Move(Dir::Right),
        _ => return None,
    })
}

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

/// What a key does on the board. `action`: the app action the key maps to,
/// when it maps to one. `in_search`: the keys are in the search field, where
/// Left, Right, Home and End move the caret. `search_text`: the search has
/// text. Esc in the search, or with text in it, clears the search and gives
/// the keys back to the board; else it closes. Page Up, Page Down and End
/// mean something on the Recorder only. `None`: not the board's key.
pub fn board_command(
    key: &str,
    action: Option<&str>,
    in_search: bool,
    search_text: bool,
    m: Mods,
) -> Option<BoardCommand> {
    use BoardCommand as C;
    if let Some(c) = action.and_then(action_command) {
        return Some(c);
    }
    if key == "escape" {
        return Some(if search_text || in_search {
            C::ClearSearch
        } else {
            C::Close
        });
    }
    if key == "enter" {
        return Some(if m.shift && !m.ctrl && !m.alt && !m.meta {
            C::GoAlt
        } else {
            C::Go
        });
    }
    if key == "+" && !in_search && !m.ctrl && !m.alt && !m.meta {
        return Some(C::ZoomIn);
    }
    if m.ctrl || m.shift || m.alt || m.meta {
        return None;
    }
    match key {
        "down" => return Some(C::Move(Dir::Down)),
        "up" => return Some(C::Move(Dir::Up)),
        _ => {}
    }
    if in_search {
        return None;
    }
    Some(match key {
        "right" => C::Move(Dir::Right),
        "left" => C::Move(Dir::Left),
        "home" => C::Fit,
        "=" => C::ZoomIn,
        "-" => C::ZoomOut,
        "pageup" => C::PageBack,
        "pagedown" => C::PageFwd,
        "end" => C::End,
        _ => return None,
    })
}

/// Type to search: a key that is not the board's own and types one character
/// goes into the search. Ctrl, Alt and ⌘ chords stay the app's. Space types
/// nothing worth a search, and `=`, `+` and `-` keep their zoom on the board.
pub fn types_into_search(ch: &str, m: Mods) -> bool {
    if m.ctrl || m.alt || m.meta {
        return false;
    }
    let mut it = ch.chars();
    let (Some(c), None) = (it.next(), it.next()) else {
        return false;
    };
    !(c.is_whitespace() || c.is_control() || matches!(c, '=' | '+' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrow_lights_the_nearest_card_that_way_and_esc_clears_before_it_closes() {
        let r = |x: f32, y: f32| Rect {
            x,
            y,
            w: 100.,
            h: 40.,
        };
        let cards = vec![
            ("a".to_owned(), r(0., 0.)),
            ("b".to_owned(), r(0., 60.)),
            ("c".to_owned(), r(200., 0.)),
        ];
        assert_eq!(nav_move(&cards, "a", Dir::Down, (50., 20.)).as_deref(), Some("b"));
        assert_eq!(nav_move(&cards, "a", Dir::Right, (50., 20.)).as_deref(), Some("c"));
        assert_eq!(nav_move(&cards, "a", Dir::Up, (50., 20.)), None);
        let m = Mods::default();
        assert_eq!(board_command("escape", None, false, true, m), Some(BoardCommand::ClearSearch));
        assert_eq!(board_command("escape", None, false, false, m), Some(BoardCommand::Close));
        assert_eq!(board_command("left", None, true, true, m), None);
        assert!(types_into_search("a", m) && !types_into_search("=", m));
    }
}
