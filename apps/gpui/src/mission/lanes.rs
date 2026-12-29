//! The ways of the Crew view's connectors, as
//! `workspace/missionControl/lanes.ts` of the desktop app finds them. A
//! connector runs only where nothing stands: across in a lane, above each
//! line of columns, and down in a gap, between two columns or at a line's
//! end.
//!
//! All connectors of one parent are one net. It leaves its face once, shares
//! one trunk and parts at its children. In a lane and in a gap each net has
//! a track of its own, `TRACK` px from the next. Two nets that do not meet
//! in a lane can share a track. A lane has room for three tracks and gets
//! higher for more.
use std::collections::HashMap;

use super::{
    grid::{Column, Group, Plan},
    layout::{Pt, Rect},
};

/// Between two tracks in a lane. In a narrow gap: `CLOSE`.
const TRACK: f32 = 12.;
const CLOSE: f32 = 10.;
/// Above the first track and under the last.
const PAD: f32 = 8.;
/// A lane with up to three tracks.
pub const LANE: f32 = 2. * PAD + 2. * TRACK;
/// The clear strip at the left of a board with more than one line, and between two grounds.
pub const MARGIN: f32 = 28.;
/// From a column's left edge to its face.
pub const INSET: f32 = 14.;

/// A place beside a column where nets run down. Its tracks lie from `lo` to `hi`, around `one`.
struct Gap {
    lo: f32,
    hi: f32,
    one: f32,
    /// It cuts a ground in two.
    cuts: bool,
    /// A fleet's name runs over it: no way in from above.
    shut: bool,
    /// Its nets, with the side of the rows they go to: -1 left, 1 right, 0 both or none.
    nets: Vec<(usize, i32)>,
    x: HashMap<usize, f32>,
}

impl Gap {
    fn has(&self, net: usize) -> bool {
        self.nets.iter().any(|(n, _)| *n == net)
    }
    fn cap(&self) -> usize {
        1 + ((self.hi - self.lo) / CLOSE).floor() as usize
    }
    fn full(&self, net: usize) -> bool {
        !self.has(net) && self.nets.len() >= self.cap()
    }
}

struct Net {
    from: String,
    /// The line of its face; Admiral: 0.
    line: usize,
    admiral: bool,
    /// Where it leaves its face. `side`: from the face's right side, else from its edge.
    x: f32,
    side: bool,
    /// The gap in which it passes each line.
    pass: HashMap<usize, usize>,
}

struct Way {
    net: usize,
    to: String,
    /// The lane it ends in. -1: inside its fleet's ground.
    lane: i32,
    /// A Skipper's face: where the line goes in.
    port: f32,
    /// An agent: the gap beside it, and the side of the row.
    gap: Option<usize>,
    right: bool,
    /// It comes in at the side of the row's own rail, so it ends beside it.
    beside: bool,
    /// The line its end stands in, and whether the end is a face.
    line: usize,
    face: bool,
}

pub struct Lanes {
    ways: Vec<Way>,
    nets: Vec<Net>,
    gaps: Vec<Gap>,
    /// Each lane's nets with their tracks, and how many tracks it has.
    tracks: Vec<HashMap<usize, usize>>,
    counts: Vec<usize>,
    pub heights: Vec<f32>,
}

/// The gaps of one line: before its first column, between each two, after the last.
fn gaps_of(p: &Plan, line: &[Group], face: f32, last_line: bool) -> Vec<Gap> {
    let gap = |lo: f32, hi: f32, one: f32, cuts: bool, shut: bool| Gap {
        lo,
        hi: hi.max(lo),
        one,
        cuts,
        shut,
        nets: Vec::new(),
        x: HashMap::new(),
    };
    let cols: Vec<(&Column, usize)> = line
        .iter()
        .enumerate()
        .flat_map(|(gi, g)| g.cols.iter().map(move |c| (c, gi)))
        .collect();
    let x0 = cols[0].0.x.round();
    let mut out = vec![if x0 >= MARGIN {
        gap((x0 - 44.).max(4.), x0 + 4., x0 - 14., false, false)
    } else {
        gap(4., x0 + 4., (x0 / 2.).round().max(4.), false, false)
    }];
    for (i, (c, gi)) in cols.iter().enumerate() {
        let g = &line[*gi];
        let end = (c.x + c.w).round();
        let next = cols.get(i + 1);
        match next {
            Some((_, ngi)) if ngi == gi => {
                // A name is about 8 px a letter; the word "fleet" and how many wait follow it.
                let name = match &g.fleet {
                    Some(f) if g.skipper.is_none() && !g.more => {
                        g.x + face / 2. + 110. + f.chars().count() as f32 * 8.
                    }
                    _ => 0.,
                };
                let one = if g.fleet.is_some() { end - 1. } else { end - 5. };
                out.push(gap(end - 6., end + 4., one, true, name > end - 8.));
            }
            Some(_) => out.push(gap(end - 3., end + 31., end + 14., false, false)),
            None => {
                let side = p.strip.as_ref().is_some_and(|s| s.side) && last_line && *gi == line.len() - 1;
                if side {
                    out.push(gap(end - 6., end + 4., end - 5., true, false));
                } else if p.x + p.w > end + MARGIN {
                    out.push(gap(end - 6., end + 24., end + 4., false, false));
                } else if p.width >= end + 24. {
                    out.push(gap(end - 4., (end + 34.).min(p.width - 4.), end + 14., false, false));
                } else {
                    out.push(gap(end - 6., p.width - 4., end - 5., false, false));
                }
            }
        }
    }
    out
}

/// The cost of two nets that run beside each other, over any number of crossings.
const CLASH: f32 = 1000.;

/// The tracks of a lane's nets, top to bottom: none on another, none beside
/// another's way down or up, with the fewest crossings.
fn assign(list: &[(Vec<f32>, Vec<f32>)]) -> (Vec<usize>, f32) {
    let n = list.len();
    let ends: Vec<(f32, f32)> = list
        .iter()
        .map(|(ups, downs)| {
            let all = ups.iter().chain(downs);
            (
                all.clone().copied().fold(f32::INFINITY, f32::min),
                all.copied().fold(f32::NEG_INFINITY, f32::max),
            )
        })
        .collect();
    let near = |a: &[f32], b: &[f32]| -> f32 {
        a.iter()
            .map(|x| b.iter().filter(|y| (x - **y).abs() < CLOSE).count() as f32)
            .sum()
    };
    let over = |xs: &[f32], e: (f32, f32)| xs.iter().filter(|x| **x > e.0 && **x < e.1).count() as f32;
    let above: Vec<Vec<f32>> = list
        .iter()
        .enumerate()
        .map(|(i, a)| {
            list.iter()
                .enumerate()
                .map(|(j, b)| CLASH * near(&a.1, &b.0) + over(&a.1, ends[j]) + over(&b.0, ends[i]))
                .collect()
        })
        .collect();
    let same: Vec<Vec<f32>> = ends
        .iter()
        .map(|a| {
            ends.iter()
                .map(|b| {
                    if a.0.max(b.0) - a.1.min(b.1) < 2. * TRACK {
                        CLASH
                    } else {
                        0.5
                    }
                })
                .collect()
        })
        .collect();
    let mut t: Vec<usize> = (0..n).collect();
    let cost = |t: &[usize]| {
        let mut used: Vec<usize> = t.to_vec();
        used.sort_unstable();
        used.dedup();
        let mut sum = 20. * used.len().saturating_sub(3) as f32;
        for i in 0..n {
            for j in 0..i {
                sum += if t[i] == t[j] {
                    same[i][j]
                } else if t[i] < t[j] {
                    above[i][j]
                } else {
                    above[j][i]
                };
            }
        }
        sum
    };
    let mut best = cost(&t);
    for _ in 0..4 {
        let mut better = false;
        for i in 0..n {
            for v in 0..n {
                if v == t[i] {
                    continue;
                }
                let was = t[i];
                t[i] = v;
                let c = cost(&t);
                if c < best {
                    best = c;
                    better = true;
                } else {
                    t[i] = was;
                }
            }
            for j in 0..i {
                t.swap(i, j);
                let c = cost(&t);
                if c < best {
                    best = c;
                    better = true;
                } else {
                    t.swap(i, j);
                }
            }
        }
        if !better {
            break;
        }
    }
    let mut used = t.clone();
    used.sort_unstable();
    used.dedup();
    (
        t.iter()
            .map(|v| used.iter().position(|u| u == v).unwrap_or(0))
            .collect(),
        best,
    )
}

struct Spot<'a> {
    line: usize,
    n: usize,
    c: &'a Column,
    g: &'a Group,
    face: bool,
}

/// The ways of the plan's ties with faces `face` px wide. They need no
/// heights, so the lanes' heights come out of them.
pub fn find_lanes(p: &Plan, face: f32) -> Lanes {
    let mut gaps: Vec<Gap> = Vec::new();
    // Each line's gaps, as indexes into `gaps`.
    let mut line_gaps: Vec<Vec<usize>> = Vec::new();
    for (i, l) in p.lines.iter().enumerate() {
        let made = if l.is_empty() {
            Vec::new()
        } else {
            gaps_of(p, l, face, i == p.lines.len() - 1)
        };
        let at = gaps.len();
        line_gaps.push((at..at + made.len()).collect());
        gaps.extend(made);
    }
    let mut spots: HashMap<&str, Spot> = HashMap::new();
    for (line, l) in p.lines.iter().enumerate() {
        let mut n = 0;
        for g in l {
            for c in &g.cols {
                if let Some(s) = &c.skipper {
                    spots.insert(s, Spot { line, n, c, g, face: true });
                }
                for id in &c.cards {
                    spots.insert(id, Spot { line, n, c, g, face: false });
                }
                n += 1;
            }
        }
    }
    let middle = |c: &Column| (c.x + INSET + face / 2.).round();
    // The first column under a fleet's name: a line leaves its face at the left of the one that comes in.
    let named = |s: &Spot| {
        s.g.fleet.is_some()
            && s.g.skipper.is_none()
            && !s.g.more
            && s.g.cols.first().is_some_and(|c| c.key == s.c.key)
    };
    let mut nets: Vec<Net> = Vec::new();
    let mut ways: Vec<Way> = Vec::new();
    // The nets into a face from above, by its Skipper.
    let mut into: HashMap<&str, Vec<usize>> = HashMap::new();
    for (from, to) in &p.ties {
        let Some(b) = spots.get(to.as_str()) else {
            continue;
        };
        let a = spots.get(from.as_str());
        if (!b.face && b.c.skipper.as_deref() == Some(from))
            || (p.admiral.as_deref() != Some(from) && !a.is_some_and(|a| a.face))
        {
            continue;
        }
        let net = match nets.iter().position(|n| n.from == *from) {
            Some(i) => i,
            None => {
                let x = match a {
                    Some(a) if named(a) => middle(a.c) - 14.,
                    Some(a) => (a.c.x + INSET + face + 10.).min(a.c.x + a.c.w - 22.).round(),
                    None => (p.x + p.w / 2.).round(),
                };
                nets.push(Net {
                    from: from.clone(),
                    line: a.map_or(0, |a| a.line),
                    admiral: a.is_none(),
                    x,
                    side: a.is_some_and(|a| !named(a)),
                    pass: HashMap::new(),
                });
                nets.len() - 1
            }
        };
        let mut port = 0.;
        if b.face {
            let list = into.entry(to.as_str()).or_default();
            if !list.contains(&net) {
                list.push(net);
            }
            let k = list.iter().position(|n| *n == net).unwrap_or(0);
            // The first comes in at the middle, others left of it, clear of the name and of the line that goes out.
            port = middle(b.c)
                - if k > 0 {
                    (14. * (k + usize::from(named(b))) as f32).min(26.)
                } else {
                    0.
                };
        }
        let inside = a.is_some_and(|a| std::ptr::eq(a.g, b.g)) && b.g.skipper.as_deref() == Some(from);
        let lane = if inside {
            -1
        } else if b.face || b.line >= nets[net].line {
            b.line as i32
        } else {
            b.line as i32 + 1
        };
        ways.push(Way {
            net,
            to: to.clone(),
            lane,
            port,
            gap: None,
            right: false,
            beside: false,
            line: b.line,
            face: b.face,
        });
    }

    // The gap beside each agent: the nearer one that has room.
    for wi in 0..ways.len() {
        let s = &spots[ways[wi].to.as_str()];
        if s.face {
            continue;
        }
        let (net, lane) = (ways[wi].net, ways[wi].lane);
        let down = lane == s.line as i32 || lane < 0;
        let mut least = f32::INFINITY;
        let mut pick = (0usize, false);
        for right in [false, true] {
            let gi = line_gaps[s.line][s.n + usize::from(right)];
            let gap = &gaps[gi];
            let taken = ways
                .iter()
                .enumerate()
                .any(|(oi, o)| oi != wi && o.to == ways[wi].to && o.gap == Some(gi));
            let c = if gap.full(net) { 500. } else { 0. }
                + if down && gap.shut { 1000. } else { 0. }
                + if taken { 30. } else { 0. }
                + (gap.one - nets[net].x).abs() * 0.02
                + if right {
                    2.
                } else if s.c.skipper.is_some() {
                    200.
                } else {
                    0.
                }
                - if gap.has(net) { 20. } else { 0. };
            if c < least {
                least = c;
                pick = (gi, right);
            }
        }
        let (gi, right) = pick;
        ways[wi].gap = Some(gi);
        ways[wi].right = right;
        ways[wi].beside = !right && s.c.skipper.is_some();
        let side = if right { -1 } else { 1 };
        match gaps[gi].nets.iter_mut().find(|(n, _)| *n == net) {
            Some(had) => {
                if had.1 != side {
                    had.1 = 0;
                }
            }
            None => gaps[gi].nets.push((net, side)),
        }
    }

    // One pass for each net through each line between its face and its children: the one with the shortest way.
    let end_x = |w: &Way, gaps: &[Gap]| w.gap.map_or(w.port, |g| gaps[g].one);
    for ni in 0..nets.len() {
        let own: Vec<usize> = (0..ways.len())
            .filter(|&i| ways[i].net == ni && ways[i].lane >= 0)
            .collect();
        if own.is_empty() {
            continue;
        }
        for dir in [1i32, -1] {
            let mut at = nets[ni].x;
            let mut lane = nets[ni].line as i32;
            loop {
                let beyond: Vec<f32> = own
                    .iter()
                    .filter(|&&i| (ways[i].lane - lane) * dir > 0)
                    .map(|&i| end_x(&ways[i], &gaps))
                    .collect();
                if beyond.is_empty() {
                    break;
                }
                let line = if dir > 0 { lane } else { lane - 1 };
                if line < 0 || line as usize >= line_gaps.len() {
                    break;
                }
                let mut here = vec![at];
                here.extend(
                    own.iter()
                        .filter(|&&i| ways[i].lane == lane)
                        .map(|&i| end_x(&ways[i], &gaps)),
                );
                let longer = |xs: &[f32], x: f32| {
                    let lo = xs.iter().copied().fold(f32::INFINITY, f32::min);
                    let hi = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    (lo - x).max(x - hi).max(0.)
                };
                let mut pass = None;
                let mut least = f32::INFINITY;
                for &gi in &line_gaps[line as usize] {
                    let g = &gaps[gi];
                    let c = longer(&here, g.one)
                        + longer(&beyond, g.one)
                        + if g.cuts { 150. } else { 0. }
                        + if g.full(ni) { 2000. } else { 0. }
                        + if g.shut { 5000. } else { 0. }
                        + (g.one - at).abs() * 0.01;
                    if c < least {
                        least = c;
                        pass = Some(gi);
                    }
                }
                let Some(gi) = pass else { break };
                if !gaps[gi].has(ni) {
                    gaps[gi].nets.push((ni, 0));
                }
                nets[ni].pass.insert(line as usize, gi);
                at = gaps[gi].one;
                lane += dir;
            }
        }
    }

    // The tracks in each gap: a net to the left column's rows at the left, one to the right column's at the right.
    let mut orders: Vec<(usize, Vec<usize>)> = Vec::new();
    for (gi, g) in gaps.iter().enumerate() {
        if !g.nets.is_empty() {
            let mut list = g.nets.clone();
            list.sort_by_key(|(_, side)| *side);
            orders.push((gi, list.into_iter().map(|(n, _)| n).collect()));
        }
    }
    let mut shift: HashMap<usize, f32> = HashMap::new();
    let lines = p.lines.len();
    let settle = |gaps: &mut [Gap], orders: &[(usize, Vec<usize>)], shift: &HashMap<usize, f32>| {
        for (gi, list) in orders {
            let g = &mut gaps[*gi];
            let k = list.len();
            let step = if k > 1 {
                (if k > 2 { CLOSE } else { TRACK }).min((g.hi - g.lo) / (k - 1) as f32)
            } else {
                0.
            };
            let span = (k - 1) as f32 * step;
            let first = (g.one + shift.get(gi).copied().unwrap_or(0.) - span / 2.)
                .max(g.lo)
                .min(g.hi - span);
            for (i, net) in list.iter().enumerate() {
                g.x.insert(*net, first + i as f32 * step);
            }
        }
        let mut cost = 0.;
        let mut tracks = Vec::with_capacity(lines);
        for lane in 0..lines {
            // Each net's runs in the lane, in the order they come up.
            let mut runs: Vec<(usize, Vec<f32>, Vec<f32>)> = Vec::new();
            let mut add = |net: usize, up: bool, x: f32| {
                let at = match runs.iter().position(|r| r.0 == net) {
                    Some(i) => i,
                    None => {
                        runs.push((net, Vec::new(), Vec::new()));
                        runs.len() - 1
                    }
                };
                let side = if up { &mut runs[at].1 } else { &mut runs[at].2 };
                if !side.contains(&x) {
                    side.push(x);
                }
            };
            for w in &ways {
                let net = &nets[w.net];
                if w.lane >= 0 && net.line == lane {
                    add(w.net, net.admiral, net.x);
                }
                if w.lane == lane as i32 {
                    let up = w.gap.is_some() && w.line < lane;
                    add(w.net, up, w.gap.map_or(w.port, |g| gaps[g].x[&w.net]));
                }
            }
            for (ni, net) in nets.iter().enumerate() {
                if let Some(g) = net.pass.get(&lane) {
                    add(ni, false, gaps[*g].x[&ni]);
                }
                if lane > 0
                    && let Some(g) = net.pass.get(&(lane - 1))
                {
                    add(ni, true, gaps[*g].x[&ni]);
                }
            }
            let list: Vec<(Vec<f32>, Vec<f32>)> =
                runs.iter().map(|r| (r.1.clone(), r.2.clone())).collect();
            let (t, c) = assign(&list);
            cost += c;
            tracks.push(runs.iter().zip(t).map(|(r, t)| (r.0, t)).collect::<HashMap<usize, usize>>());
        }
        (cost, tracks)
    };
    let mut best = settle(&mut gaps, &orders, &shift);
    // Two nets that change places from one line to the next would run beside each other: they change places in a gap.
    for oi in 0..orders.len() {
        let gi = orders[oi].0;
        let mut i = 1;
        while i < orders[oi].1.len() && best.0 >= CLASH {
            let side = |n: usize| gaps[gi].nets.iter().find(|(k, _)| *k == n).map_or(0, |(_, s)| *s);
            if side(orders[oi].1[i - 1]) < 0 && side(orders[oi].1[i]) > 0 {
                i += 1;
                continue;
            }
            orders[oi].1.swap(i - 1, i);
            let next = settle(&mut gaps, &orders, &shift);
            if next.0 < best.0 {
                best = next;
            } else {
                orders[oi].1.swap(i - 1, i);
            }
            i += 1;
        }
    }
    // Or the tracks of a gap move a little.
    for oi in 0..orders.len() {
        let gi = orders[oi].0;
        for by in [-10., 10.] {
            if best.0 < CLASH {
                break;
            }
            let was = shift.get(&gi).copied().unwrap_or(0.);
            shift.insert(gi, by);
            let next = settle(&mut gaps, &orders, &shift);
            if next.0 < best.0 {
                best = next;
            } else {
                shift.insert(gi, was);
            }
        }
    }
    if !orders.is_empty() {
        best = settle(&mut gaps, &orders, &shift);
    }
    let counts: Vec<usize> = best
        .1
        .iter()
        .map(|t| t.values().map(|v| v + 1).max().unwrap_or(0))
        .collect();
    let heights = counts
        .iter()
        .map(|&n| LANE.max(2. * PAD + (n as f32 - 1.) * TRACK))
        .collect();
    Lanes {
        ways,
        nets,
        gaps,
        tracks: best.1,
        counts,
        heights,
    }
}

/// The ways as corner points, by `from>to`. `tops`: each line's top;
/// `inner`: the way inside a ground, under its top.
pub fn draw_lanes(
    l: &Lanes,
    tops: &[f32],
    inner: f32,
    card: impl Fn(&str) -> Option<Rect>,
    faces: &HashMap<String, Rect>,
) -> HashMap<String, Vec<Pt>> {
    let mut out = HashMap::new();
    let track_y = |net: usize, lane: usize| {
        (tops[lane] - (l.heights[lane] + (l.counts[lane] as f32 - 1.) * TRACK) / 2.).round()
            + l.tracks[lane].get(&net).copied().unwrap_or(0) as f32 * TRACK
    };
    let mut rows: HashMap<(String, bool), usize> = HashMap::new();
    for w in &l.ways {
        let net = &l.nets[w.net];
        let (Some(f), Some(r)) = (faces.get(&net.from), card(&w.to)) else {
            continue;
        };
        let mut pts: Vec<Pt> = if net.admiral {
            vec![Pt { x: net.x, y: f.y + f.h - 4. }]
        } else if net.side {
            vec![
                Pt { x: f.x + f.w * 0.75, y: f.y + f.h / 2. },
                Pt { x: net.x, y: f.y + f.h / 2. },
            ]
        } else {
            vec![Pt { x: net.x, y: f.y + f.h * 0.4 }]
        };
        let mut x = net.x;
        let mut y = tops[net.line] + inner;
        if w.lane >= 0 {
            y = track_y(w.net, net.line);
            let mut lane = net.line as i32;
            while lane != w.lane {
                let next = if lane < w.lane { lane + 1 } else { lane - 1 };
                let Some(g) = net.pass.get(&(lane.min(next) as usize)) else {
                    break;
                };
                let gx = l.gaps[*g].x[&w.net];
                pts.push(Pt { x, y });
                pts.push(Pt { x: gx, y });
                x = gx;
                y = track_y(w.net, next as usize);
                lane = next;
            }
        }
        pts.push(Pt { x, y });
        if w.face {
            if let Some(face) = faces.get(&w.to) {
                pts.push(Pt { x: w.port, y });
                pts.push(Pt { x: w.port, y: face.y + face.h * 0.4 });
            }
        } else if let Some(g) = w.gap {
            let gx = l.gaps[g].x[&w.net];
            // Two nets to one side of one row end apart.
            let n = rows.entry((w.to.clone(), w.right)).or_default();
            let ry = r.y + [14., 24., 4.][(*n + usize::from(w.beside)).min(2)];
            *n += 1;
            pts.push(Pt { x: gx, y });
            pts.push(Pt { x: gx, y: ry });
            pts.push(Pt { x: if w.right { r.x + r.w } else { r.x }, y: ry });
        }
        out.insert(format!("{}>{}", net.from, w.to), orth(&pts));
    }
    out
}

/// The corners of a right-angle path through `pts`. Repeated and
/// straight-through points drop out.
pub fn orth(pts: &[Pt]) -> Vec<Pt> {
    let mut p: Vec<Pt> = Vec::new();
    for q in pts {
        if p.last() != Some(q) {
            p.push(*q);
        }
    }
    let n = p.len();
    (0..n)
        .filter(|&i| {
            i == 0
                || i == n - 1
                || !((p[i - 1].x == p[i].x && p[i].x == p[i + 1].x)
                    || (p[i - 1].y == p[i].y && p[i].y == p[i + 1].y))
        })
        .map(|i| p[i])
        .collect()
}

/// The points of the path through `corners`, each corner rounded by up to
/// `r` and drawn as short lines.
pub fn rounded(corners: &[Pt], r: f32) -> Vec<Pt> {
    let k = corners;
    if k.len() < 3 {
        return k.to_vec();
    }
    let mut out = vec![k[0]];
    for i in 1..k.len() - 1 {
        let (a, b, c) = (k[i - 1], k[i], k[i + 1]);
        let l1 = (b.x - a.x).hypot(b.y - a.y);
        let l2 = (c.x - b.x).hypot(c.y - b.y);
        if l1 == 0. || l2 == 0. {
            continue;
        }
        let rr = r.min(l1 / 2.).min(l2 / 2.);
        let p0 = Pt { x: b.x + (a.x - b.x) / l1 * rr, y: b.y + (a.y - b.y) / l1 * rr };
        let p1 = Pt { x: b.x + (c.x - b.x) / l2 * rr, y: b.y + (c.y - b.y) / l2 * rr };
        // A quadratic curve from p0 to p1 with its control at the corner.
        for s in 0..=4 {
            let t = s as f32 / 4.;
            let u = 1. - t;
            out.push(Pt {
                x: u * u * p0.x + 2. * u * t * b.x + t * t * p1.x,
                y: u * u * p0.y + 2. * u * t * b.y + t * t * p1.y,
            });
        }
    }
    out.push(k[k.len() - 1]);
    out
}
