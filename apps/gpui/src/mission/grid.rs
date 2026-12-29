//! Mission control's Crew view, the pure part of the layout, as
//! `workspace/missionControl/grid.ts` of the desktop app has it. Admiral
//! stands on top. Each Skipper has a column, with its face on top and its
//! agents under it. A project with sessions and no Skipper has a column too,
//! with its badge in place of the face. A fleet is one ground behind its
//! columns, its own Skipper first; the projects in no fleet stand on a
//! ground of their own. The projects with nothing are one strip.
//!
//! The window's width makes the lines. The height gives way in this order:
//! the tallest columns fold their working agents to one line, then every
//! column, then the faces get smaller, then the board scrolls. An agent
//! that needs you or failed never folds.
//!
//! Three steps: `plan_graph` gives the lines and the widths, the board
//! measures its text at those widths, and `layout_graph` places all of it in
//! the height it gets.
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::{
    lanes::{self, INSET, LANE, Lanes, MARGIN},
    layout::{At, Cluster, GPlan, GProject, Graph, Ground, PlanBox, Placed, Pt, Rect},
};

/// The least width of a column, and the widest. A column with no agents takes `CALM` of a full one.
const MIN_W: f32 = 196.;
const MAX_W: f32 = 300.;
const CALM: f32 = 0.74;
/// Between two grounds in a line: connectors run down there.
const GAP: f32 = MARGIN;
/// Above the strip, and above the first line when nobody stands over it.
const STRIP_GAP: f32 = 20.;
/// The strip of projects with nothing: the least room beside the last line, and the least width on its own.
const STRIP_SIDE: f32 = 340.;
const STRIP_MIN: f32 = 880.;

pub const PLAN_H: f32 = 20.;
/// A folded agent.
pub const LINE_H: f32 = 28.;
const LINE_TILE_GAP: f32 = 6.;
/// From a column's left edge to its agents under a Skipper: the rail runs between.
const INDENT: f32 = 30.;
const TILE_RIGHT: f32 = 10.;
/// From the face to the text under it, and from the text to the agents.
const FACE_TEXT: f32 = 8.;
const TEXT_TILES: f32 = 14.;
const FOOT: f32 = 12.;

/// The faces, the space above them and between open agents.
#[derive(Clone, Copy)]
struct Size {
    admiral: f32,
    face: f32,
    top: f32,
    gap: f32,
}
const LARGE: Size = Size { admiral: 152., face: 112., top: 42., gap: 16. };
const NORMAL: Size = Size { admiral: 108., face: 76., top: 34., gap: 10. };
const SMALL: Size = Size { admiral: 76., face: 56., top: 26., gap: 10. };

/// From NORMAL (0) to LARGE (1).
fn grown(k: f32) -> Size {
    let f = |n: f32, l: f32| (n + (l - n) * k).round();
    Size {
        admiral: f(NORMAL.admiral, LARGE.admiral),
        face: f(NORMAL.face, LARGE.face),
        top: f(NORMAL.top, LARGE.top),
        gap: f(NORMAL.gap, LARGE.gap),
    }
}

/// A column: a Skipper with its agents, or a project with agents and no Skipper.
#[derive(Clone)]
pub struct Column {
    /// `project:<name>`, or `fleet:<name>` for the fleet's own Skipper.
    pub key: String,
    pub skipper: Option<String>,
    pub cards: Vec<String>,
    pub plans: Vec<GPlan>,
    pub x: f32,
    pub w: f32,
}

#[derive(Clone)]
pub struct Group {
    /// `fleet:<name>`, or `None` for the projects in no fleet.
    pub fleet: Option<String>,
    /// The fleet's own Skipper, when it has one: its line reaches the others.
    pub skipper: Option<String>,
    /// A group that goes on from the line above.
    pub more: bool,
    pub cols: Vec<Column>,
    pub x: f32,
    pub w: f32,
}

/// The projects with nothing, in board order: a fleet's together.
pub struct Quiet {
    pub fleet: Option<String>,
    pub keys: Vec<String>,
}

pub struct Strip {
    pub x: f32,
    pub w: f32,
    pub side: bool,
}

pub struct Plan {
    pub width: f32,
    pub admiral: Option<String>,
    pub lines: Vec<Vec<Group>>,
    /// The block that the lines fill: Admiral stands over its middle.
    pub x: f32,
    pub w: f32,
    pub quiet: Vec<Quiet>,
    /// Where the strip goes: beside the last line, or under all lines.
    pub strip: Option<Strip>,
    /// The connectors, the crew's own first.
    pub ties: Vec<(String, String)>,
    /// The ways, by the width of a face.
    lanes: RefCell<HashMap<u32, Rc<Lanes>>>,
}

impl Plan {
    pub fn columns(&self) -> impl Iterator<Item = &Column> {
        self.lines.iter().flatten().flat_map(|g| g.cols.iter())
    }

    fn lanes_of(&self, face: f32) -> Rc<Lanes> {
        self.lanes
            .borrow_mut()
            .entry(face as u32)
            .or_insert_with(|| Rc::new(lanes::find_lanes(self, face)))
            .clone()
    }
}

fn weight(c: &Column) -> f32 {
    if c.cards.is_empty() { CALM } else { 1. }
}
fn units(cols: &[Column]) -> f32 {
    cols.iter().map(weight).sum()
}

/// The crew's own connectors, then the ledger's. Admiral's to a Skipper of a
/// fleet is the fleet Skipper's line to it: one line into each face.
fn ties_of(admiral: Option<&str>, groups: &[Group], ledger: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut over: HashMap<&str, &str> = HashMap::new();
    for g in groups {
        for c in &g.cols {
            let owner = if Some(&c.key) == g.fleet.as_ref() {
                admiral
            } else {
                g.skipper.as_deref().or(admiral)
            };
            if let (Some(s), Some(owner)) = (c.skipper.as_deref(), owner) {
                out.push((owner.to_owned(), s.to_owned()));
                over.insert(s, owner);
            }
        }
    }
    for (from, to) in ledger {
        let from = if Some(from.as_str()) == admiral {
            over.get(to.as_str()).copied().unwrap_or(from)
        } else {
            from
        };
        let tie = (from.to_owned(), to.clone());
        if !out.contains(&tie) {
            out.push(tie);
        }
    }
    out
}

/// The lines, the columns and their widths, from the data and the width
/// alone. `ledger`: the hand-offs and the tasks to draw.
pub fn plan_graph(g: &Graph, width: f32, ledger: &[(String, String)]) -> Plan {
    let mut quiet: Vec<Quiet> = Vec::new();
    let mut groups: Vec<Group> = Vec::new();
    let mut group = |fleet: Option<&str>, skipper: Option<&str>, projects: &[GProject]| {
        let mut cols = Vec::new();
        if let (Some(f), Some(s)) = (fleet, skipper) {
            cols.push(Column {
                key: f.to_owned(),
                skipper: Some(s.to_owned()),
                cards: Vec::new(),
                plans: Vec::new(),
                x: 0.,
                w: 0.,
            });
        }
        let mut none = Vec::new();
        for p in projects {
            if p.skipper.is_some() || !p.cards.is_empty() {
                cols.push(Column {
                    key: p.key.clone(),
                    skipper: p.skipper.clone(),
                    cards: p.cards.clone(),
                    plans: p.plans.clone(),
                    x: 0.,
                    w: 0.,
                });
            } else {
                none.push(p.key.clone());
            }
        }
        if !none.is_empty() {
            quiet.push(Quiet { fleet: fleet.map(str::to_owned), keys: none });
        }
        if !cols.is_empty() {
            groups.push(Group {
                fleet: fleet.map(str::to_owned),
                skipper: skipper.map(str::to_owned),
                more: false,
                cols,
                x: 0.,
                w: 0.,
            });
        }
    };
    for f in &g.fleets {
        group(Some(&f.key), f.skipper.as_deref(), &f.projects);
    }
    group(None, None, &g.projects);
    let ties = ties_of(g.admiral.as_deref(), &groups, ledger);

    let need = |line: &[Group]| {
        line.iter().map(|gr| units(&gr.cols) * MIN_W).sum::<f32>()
            + line.len().saturating_sub(1) as f32 * GAP
    };
    let mut left = 0.;
    let mut lines: Vec<Vec<Group>> = Vec::new();
    if !groups.is_empty() && need(&groups) > width {
        left = MARGIN;
        let room = (width - left).max(MIN_W);
        lines.push(Vec::new());
        for gr in groups {
            let mut with = lines.last().cloned().unwrap_or_default();
            with.push(gr.clone());
            if need(&with) <= room {
                lines.last_mut().expect("a line").push(gr);
                continue;
            }
            if lines.last().is_some_and(|l| !l.is_empty()) {
                lines.push(Vec::new());
            }
            // A group wider than a line goes on in the next one.
            let mut part = Group { cols: Vec::new(), ..gr.clone() };
            for c in gr.cols {
                let mut cols = part.cols.clone();
                cols.push(c.clone());
                if !part.cols.is_empty() && need(&[Group { cols, ..part.clone() }]) > room {
                    lines.last_mut().expect("a line").push(part.clone());
                    lines.push(Vec::new());
                    part = Group { more: true, cols: Vec::new(), ..part };
                }
                part.cols.push(c);
            }
            lines.last_mut().expect("a line").push(part);
        }
    } else if !groups.is_empty() {
        lines.push(groups);
    }
    let room = (width - left).max(MIN_W);
    // One unit for every line, so the columns are one width on the whole board.
    let unit = lines
        .iter()
        .map(|l| {
            (room - (l.len() as f32 - 1.) * GAP) / l.iter().map(|gr| units(&gr.cols)).sum::<f32>()
        })
        .fold(if lines.is_empty() { 0. } else { MAX_W }, f32::min);
    let wide = |l: &[Group]| {
        l.iter().map(|gr| units(&gr.cols) * unit).sum::<f32>() + (l.len() as f32 - 1.) * GAP
    };
    let w = lines.iter().map(|l| wide(l)).fold(0., f32::max);
    let x0 = left + ((room - w) / 2.).max(0.);
    for l in &mut lines {
        let mut x = x0;
        for gr in l.iter_mut() {
            gr.x = x;
            for c in &mut gr.cols {
                c.x = x;
                c.w = weight(c) * unit;
                x += c.w;
            }
            gr.w = x - gr.x;
            x += GAP;
        }
    }
    let last = lines.last().and_then(|l| l.last());
    let mut strip = None;
    if !quiet.is_empty() {
        let free = last.map_or(0., |l| x0 + w - (l.x + l.w));
        // Beside the projects in no fleet only: a fleet's ground holds its own columns.
        match last {
            Some(l) if l.fleet.is_none() && free >= STRIP_SIDE => {
                strip = Some(Strip { x: l.x + l.w, w: free, side: true });
            }
            _ => {
                let sw = room.min(w.max(STRIP_MIN));
                strip = Some(Strip { x: left + (room - sw) / 2., w: sw, side: false });
            }
        }
    }
    // The ground of the last line runs to the block's end: no line stops in the dark.
    for l in &mut lines {
        if let Some(end) = l.last_mut() {
            end.w = x0 + w - end.x;
        }
    }
    let (sx, sw) = strip.as_ref().map_or((0., width), |s| (s.x, s.w));
    Plan {
        width,
        admiral: g.admiral.clone(),
        ties,
        lines,
        x: if w > 0. { x0 } else { sx },
        w: if w > 0. { w } else { sw },
        quiet,
        strip,
        lanes: RefCell::default(),
    }
}

/// Where a column's agents stand: the left edge and the width.
pub fn tile_box(c: &Column) -> (f32, f32) {
    let x = c.x + if c.skipper.is_some() { INDENT } else { INSET };
    (x, c.x + c.w - TILE_RIGHT - x)
}

/// What the board measured at the plan's widths.
#[derive(Default)]
pub struct Sizes {
    /// The text under a column's face or badge, by column key.
    pub text: HashMap<String, f32>,
    /// An agent's card, open.
    pub card: HashMap<String, f32>,
    /// The cards that are one line in any case: at a prompt, idle or done.
    pub line: HashSet<String>,
    /// The cards that can fold: they work. Not one that needs you or failed.
    pub folds: HashSet<String>,
    pub strip: f32,
    /// The width of Admiral's lines.
    pub admiral: f32,
}

impl Sizes {
    fn text(&self, key: &str) -> f32 {
        self.text.get(key).copied().unwrap_or(0.)
    }
    fn card(&self, id: &str) -> f32 {
        self.card.get(id).copied().unwrap_or(0.)
    }
}

struct Made {
    size: Size,
    /// The columns whose working agents are one line.
    folded: HashSet<String>,
    heads: Vec<f32>,
    /// The lane above each line.
    lanes: Vec<f32>,
    lines: Vec<f32>,
    top: f32,
    total: f32,
}

fn columns(l: &[Group]) -> impl Iterator<Item = &Column> {
    l.iter().flat_map(|g| g.cols.iter())
}

fn column_body(c: &Column, m: &Sizes, folded: bool, gap: f32) -> f32 {
    let mut h = c.plans.iter().filter(|p| !p.cards.is_empty()).count() as f32 * PLAN_H;
    for id in &c.cards {
        h += if m.line.contains(id) || (folded && m.folds.contains(id)) {
            LINE_H + LINE_TILE_GAP
        } else {
            m.card(id) + gap
        };
    }
    h
}

fn make(p: &Plan, m: &Sizes, size: Size, folded: HashSet<String>) -> Made {
    let heads: Vec<f32> = p
        .lines
        .iter()
        .map(|l| {
            size.top + size.face + FACE_TEXT + columns(l).map(|c| m.text(&c.key)).fold(0., f32::max) + TEXT_TILES
        })
        .collect();
    let mut lines: Vec<f32> = p
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            heads[i]
                + columns(l)
                    .map(|c| column_body(c, m, folded.contains(&c.key), size.gap))
                    .fold(0., f32::max)
                + FOOT
        })
        .collect();
    let side = p.strip.as_ref().is_some_and(|s| s.side);
    if side && let Some(last) = lines.last_mut() {
        *last = last.max(m.strip);
    }
    let lanes = p.lanes_of(size.face).heights.clone();
    // Admiral's card ends where the first lane starts. With nobody to draw a line from, the first line starts under a small space.
    let alone = !p.columns().any(|c| c.skipper.is_some());
    let first = lanes.first().copied();
    let top = if p.admiral.is_some() {
        size.admiral + 22. + first.unwrap_or(LANE)
    } else if alone {
        STRIP_GAP
    } else {
        first.unwrap_or(0.)
    };
    let strip = match &p.strip {
        Some(s) if !s.side => m.strip + if lines.is_empty() { 0. } else { STRIP_GAP },
        _ => 0.,
    };
    let total = top + lines.iter().sum::<f32>() + lanes.iter().skip(1).sum::<f32>() + strip;
    Made { size, folded, heads, lanes, lines, top, total }
}

fn can_fold(c: &Column, m: &Sizes) -> bool {
    c.cards.iter().any(|id| m.folds.contains(id))
}

/// The height with everything open, and the least one. Hosts that share a
/// board's height take theirs from it; this client shows one Host.
#[cfg(test)]
pub fn heights(p: &Plan, m: &Sizes) -> (f32, f32) {
    let all = p.columns().filter(|c| can_fold(c, m)).map(|c| c.key.clone()).collect();
    (make(p, m, NORMAL, HashSet::new()).total, make(p, m, SMALL, all).total)
}

/// The first step that fits `room`; the last one when none does.
fn choose(p: &Plan, m: &Sizes, room: f32) -> Made {
    for k in [1., 0.75, 0.5, 0.25] {
        let roomy = make(p, m, grown(k), HashSet::new());
        if roomy.total <= room {
            return roomy;
        }
    }
    let mut folded: HashSet<String> = HashSet::new();
    let mut made = make(p, m, NORMAL, folded.clone());
    while made.total > room {
        // The tallest column of a line sets its height, so it folds first.
        let mut next: Option<&Column> = None;
        let mut over = f32::NEG_INFINITY;
        for c in p.columns() {
            if folded.contains(&c.key) || !can_fold(c, m) {
                continue;
            }
            let h = column_body(c, m, false, NORMAL.gap);
            if h > over {
                next = Some(c);
                over = h;
            }
        }
        let Some(next) = next else { break };
        folded.insert(next.key.clone());
        made = make(p, m, NORMAL, folded.clone());
    }
    if made.total <= room {
        made
    } else {
        make(p, m, SMALL, folded)
    }
}

/// Places the whole board in `room` px of height. What does not fit scrolls.
pub fn layout_graph(p: &Plan, m: &Sizes, room: f32) -> Placed {
    let Made { size, folded, heads, lanes, mut lines, top, total } = choose(p, m, room);
    let mut out = Placed {
        face: size.face,
        name: size.top + size.face + FACE_TEXT,
        w: p.width,
        h: total.max(room),
        ..Placed::default()
    };
    // A single line takes the height that is left.
    let spare = (room - total).max(0.);
    if let Some(last) = lines.last_mut() {
        *last += spare;
    }
    let mid = p.x + p.w / 2.;
    if let Some(a) = &p.admiral {
        let x = (mid - size.admiral / 2.).max(8.);
        out.faces.insert(a.clone(), Rect { x, y: 16., w: size.admiral, h: size.admiral });
        out.cards.push((
            a.clone(),
            Rect {
                x: x - 8.,
                y: 8.,
                w: (size.admiral + 44. + m.admiral).min(p.width - x),
                h: size.admiral + 14.,
            },
        ));
    }
    let mut y = top;
    let mut tops = Vec::new();
    for (i, l) in p.lines.iter().enumerate() {
        if i > 0 {
            y += lanes[i];
        }
        tops.push(y);
        for g in l {
            let rect = Rect { x: g.x, y, w: g.w, h: lines[i] };
            out.grounds.push(Ground { r: rect, fleet: g.fleet.clone() });
            if let Some(f) = g.fleet.as_ref().filter(|_| !g.more) {
                out.clusters.push((f.clone(), Cluster { r: rect, rule: false }));
            }
            for (n, c) in g.cols.iter().enumerate() {
                if Some(&c.key) != g.fleet.as_ref() {
                    out.clusters.push((
                        c.key.clone(),
                        Cluster {
                            r: Rect { x: c.x, y, w: c.w, h: lines[i] },
                            rule: g.fleet.is_none() && n > 0,
                        },
                    ));
                }
                let face_y = y + size.top;
                let text = face_y + size.face + FACE_TEXT;
                if let Some(s) = &c.skipper {
                    out.faces.insert(
                        s.clone(),
                        Rect { x: c.x + INSET, y: face_y, w: size.face, h: size.face },
                    );
                    out.cards.push((
                        s.clone(),
                        Rect {
                            x: c.x + 8.,
                            y: face_y - 4.,
                            w: c.w - 18.,
                            h: size.face + FACE_TEXT + m.text(&c.key) + 8.,
                        },
                    ));
                    let owner = if Some(&c.key) == g.fleet.as_ref() {
                        None
                    } else {
                        g.skipper.clone()
                    };
                    out.at.push((s.clone(), At { owner, rail: None }));
                }
                let rail = c
                    .skipper
                    .as_ref()
                    .map(|s| (s.clone(), c.x + INDENT - 11., text + m.text(&c.key) + 4.));
                let (bx, bw) = tile_box(c);
                let mut ty = y + heads[i];
                let in_plan: HashSet<&String> = c.plans.iter().flat_map(|pl| &pl.cards).collect();
                let loose: Vec<String> = c.cards.iter().filter(|id| !in_plan.contains(id)).cloned().collect();
                for pl in c.plans.iter().map(Some).chain([None]) {
                    let ids = pl.map_or(&loose, |pl| &pl.cards);
                    if ids.is_empty() {
                        continue;
                    }
                    if let Some(pl) = pl {
                        out.plans.push(PlanBox {
                            plan: pl.clone(),
                            r: Rect { x: bx, y: ty, w: bw, h: PLAN_H },
                        });
                        ty += PLAN_H;
                    }
                    for id in ids {
                        let line = m.line.contains(id) || (folded.contains(&c.key) && m.folds.contains(id));
                        let h = if line { LINE_H } else { m.card(id) };
                        if line {
                            out.folded.insert(id.clone());
                        }
                        out.cards.push((id.clone(), Rect { x: bx, y: ty, w: bw, h }));
                        out.at.push((id.clone(), At { owner: g.skipper.clone(), rail: rail.clone() }));
                        ty += h + if line { LINE_TILE_GAP } else { size.gap };
                    }
                }
            }
        }
        y += lines[i];
    }
    if let Some(s) = &p.strip {
        let h = if s.side { lines.last().copied().unwrap_or(0.) } else { m.strip };
        let sy = if s.side {
            y - h
        } else if lines.is_empty() {
            top
        } else {
            y + STRIP_GAP
        };
        out.strip = Some(Rect { x: s.x, y: sy, w: s.w, h });
    }
    let found = p.lanes_of(size.face);
    out.routes = lanes::draw_lanes(
        &found,
        &tops,
        (size.top / 2.).round() - 2.,
        |id| out.card(id),
        &out.faces,
    );
    out
}

/// The connector from `from`, a face, to `to`, a face or an agent, as
/// corner points. `None` when the board has none. A Skipper's line to its
/// own agents runs down its rail; lanes.rs has the others.
pub fn route(p: &Placed, from: &str, to: &str) -> Option<Vec<Pt>> {
    let rail = p.at(to).and_then(|a| a.rail.as_ref());
    match (rail, p.card(to)) {
        (Some((owner, x, y)), Some(r)) if owner == from => Some(lanes::orth(&[
            Pt { x: *x, y: *y },
            Pt { x: *x, y: r.y + 14. },
            Pt { x: r.x, y: r.y + 14. },
        ])),
        _ => p.routes.get(&format!("{from}>{to}")).cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission::layout::GFleet;

    fn project(name: &str, skipper: Option<&str>, cards: &[&str]) -> GProject {
        GProject {
            key: format!("project:{name}"),
            skipper: skipper.map(str::to_owned),
            cards: cards.iter().map(|c| (*c).to_owned()).collect(),
            plans: Vec::new(),
        }
    }

    #[test]
    fn a_crew_places_every_card_and_routes_each_tie() {
        let g = Graph {
            admiral: Some("adm".into()),
            fleets: vec![GFleet {
                key: "fleet:north".into(),
                skipper: Some("fs".into()),
                projects: vec![project("a", Some("sa"), &["a1", "a2"]), project("b", None, &["b1"])],
            }],
            projects: vec![project("c", Some("sc"), &["c1"]), project("idle", None, &[])],
        };
        let ledger = vec![("adm".to_owned(), "sa".to_owned()), ("sc".to_owned(), "a1".to_owned())];
        let plan = plan_graph(&g, 1200., &ledger);
        assert_eq!(plan.lines.len(), 1);
        assert_eq!(plan.quiet.len(), 1);
        let mut m = Sizes::default();
        for id in ["a1", "a2", "b1", "c1"] {
            m.card.insert(id.into(), 80.);
        }
        for c in plan.columns() {
            m.text.insert(c.key.clone(), 60.);
        }
        m.strip = 40.;
        let (open, least) = heights(&plan, &m);
        assert!(open >= least);
        let placed = layout_graph(&plan, &m, 700.);
        for id in ["adm", "fs", "sa", "sc", "a1", "a2", "b1", "c1"] {
            assert!(placed.card(id).is_some(), "{id} has a place");
        }
        // The fleet Skipper's line carries Admiral's hand-off to a Skipper of its fleet.
        assert!(route(&placed, "fs", "sa").is_some());
        assert!(route(&placed, "adm", "fs").is_some());
        assert!(route(&placed, "adm", "sc").is_some());
        // A Skipper's own agent hangs on its rail, and a task from another Skipper has a way.
        assert_eq!(route(&placed, "sa", "a2").map(|p| p.len()), Some(3));
        assert!(route(&placed, "sc", "a1").is_some());
        assert!(placed.strip.is_some());
    }
}
