/**
 * The ways of the Crew view's connectors (no DOM). A connector runs only
 * where nothing stands: across in a lane, above each line of columns, and
 * down in a gap, between two columns or at a line's end.
 *
 * All connectors of one parent are one net. It leaves its face once, shares
 * one trunk and parts at its children. In a lane and in a gap each net has a
 * track of its own, `TRACK` px from the next. Two nets that do not meet in a
 * lane can share a track. A lane has room for three tracks and gets higher
 * for more, so the board stays as it is while one or two tasks come and go.
 *
 * A Skipper is reached from the lane above it. An agent is reached from the
 * gap beside its row, out of the lane nearer to the parent: no name is on that
 * way. An agent with its own Skipper has that Skipper's rail at its left, so
 * others come from its right while there is room. A fleet's Skipper reaches its fleet inside the
 * fleet's ground, in the clear space above the faces.
 */
import type { Column, Group, Plan } from "./grid.ts";

/** Between two tracks in a lane. In a narrow gap: `CLOSE`. */
const TRACK = 12;
export const CLOSE = 10;
/** Above the first track and under the last. */
const PAD = 8;
/** A lane with up to three tracks. */
export const LANE = 2 * PAD + 2 * TRACK;
/** The clear strip at the left of a board with more than one line, and between two grounds. */
export const MARGIN = 28;
/** From a column's left edge to its face. */
export const INSET = 14;

/** A connector, from a parent's session to a child's. */
export type Tie = [from: string, to: string];

/** A place beside a column where nets run down. Its tracks lie from `lo` to `hi`, around `one`. */
interface Gap {
  lo: number;
  hi: number;
  one: number;
  /** It cuts a ground in two: a net that passes the line takes another way when one is near. */
  cuts: boolean;
  /** A fleet's name runs over it: no way in from above. */
  shut: boolean;
  /** Its nets, with the side of the rows they go to: -1 left, 1 right, 0 both or none. */
  nets: Map<Net, number>;
  x: Map<Net, number>;
}
interface Net {
  from: string;
  /** The line of its face; Admiral: 0. */
  line: number;
  admiral: boolean;
  /** Where it leaves its face. `side`: from the face's right side, else from its edge. */
  x: number;
  side: boolean;
  /** The gap in which it passes each line. */
  pass: Map<number, Gap>;
}
interface Way {
  net: Net;
  to: string;
  /** The lane it ends in. -1: inside its fleet's ground. */
  lane: number;
  /** A Skipper's face: where the line goes in. */
  port: number;
  /** An agent: the gap beside it, and the side of the row. */
  gap: Gap | null;
  right: boolean;
  /** It comes in at the side of the row's own rail, so it ends beside it. */
  beside: boolean;
}
export interface Lanes {
  ways: Way[];
  /** Each lane's nets with their tracks, and how many tracks it has. */
  tracks: Map<Net, number>[];
  counts: number[];
  heights: number[];
}

const cap = (g: Gap) => 1 + Math.floor((g.hi - g.lo) / CLOSE);
const full = (g: Gap, n: Net) => !g.nets.has(n) && g.nets.size >= cap(g);

/** The gaps of one line: before its first column, between each two, after the last. */
function gapsOf(p: Plan, line: Group[], face: number): Gap[] {
  const gap = (lo: number, hi: number, one: number, cuts = false, shut = false): Gap => ({ lo, hi: Math.max(lo, hi), one, cuts, shut, nets: new Map(), x: new Map() });
  const cols = line.flatMap((g) => g.cols.map((c) => ({ c, g })));
  const x0 = Math.round(cols[0].c.x);
  const out = [x0 >= MARGIN ? gap(Math.max(4, x0 - 44), x0 + 4, x0 - 14) : gap(4, x0 + 4, Math.max(4, Math.round(x0 / 2)))];
  cols.forEach(({ c, g }, i) => {
    const end = Math.round(c.x + c.w);
    const next = cols[i + 1];
    if (next && next.g === g) {
      // A name is about 8 px a letter; the word "fleet" and how many wait follow it.
      const name = g.fleet && !g.skipper && !g.more ? g.x + face / 2 + 110 + g.fleet.length * 8 : 0;
      out.push(gap(end - 6, end + 4, g.fleet ? end - 1 : end - 5, true, name > end - 8));
    } else if (next) out.push(gap(end - 3, end + 31, end + 14));
    else if (p.strip?.side && g === p.lines[p.lines.length - 1].at(-1)) out.push(gap(end - 6, end + 4, end - 5, true));
    else if (p.x + p.w > end + MARGIN) out.push(gap(end - 6, end + 24, end + 4));
    else if (p.width >= end + 24) out.push(gap(end - 4, Math.min(end + 34, p.width - 4), end + 14));
    else out.push(gap(end - 6, p.width - 4, end - 5));
  });
  return out;
}

/** The cost of two nets that run beside each other, over any number of crossings. */
const CLASH = 1000;

/** The tracks of a lane's nets, top to bottom: none on another, none beside another's way down or up, with the fewest crossings. */
function assign(list: { ups: number[]; downs: number[] }[]): { t: number[]; cost: number } {
  const n = list.length;
  const ends = list.map(({ ups, downs }) => [Math.min(...ups, ...downs), Math.max(...ups, ...downs)]);
  const near = (a: number[], b: number[]) => a.reduce((k, x) => k + b.filter((y) => Math.abs(x - y) < CLOSE).length, 0);
  const over = (xs: number[], [lo, hi]: number[]) => xs.filter((x) => x > lo && x < hi).length;
  const above = list.map((a, i) => list.map((b, j) => CLASH * near(a.downs, b.ups) + over(a.downs, ends[j]) + over(b.ups, ends[i])));
  const same = ends.map((a) => ends.map((b) => (Math.max(a[0], b[0]) - Math.min(a[1], b[1]) < 2 * TRACK ? CLASH : 0.5)));
  const t = list.map((_, i) => i);
  const cost = () => {
    let sum = 20 * Math.max(0, new Set(t).size - 3);
    for (let i = 0; i < n; i++) for (let j = 0; j < i; j++) sum += t[i] === t[j] ? same[i][j] : t[i] < t[j] ? above[i][j] : above[j][i];
    return sum;
  };
  let best = cost();
  for (let round = 0, better = true; better && round < 4; round++) {
    better = false;
    const attempt = (change: () => void) => {
      const was = [...t];
      change();
      const c = cost();
      if (c < best) [best, better] = [c, true];
      else was.forEach((v, i) => (t[i] = v));
    };
    for (let i = 0; i < n; i++) {
      for (let v = 0; v < n; v++) if (v !== t[i]) attempt(() => (t[i] = v));
      for (let j = 0; j < i; j++) attempt(() => ([t[i], t[j]] = [t[j], t[i]]));
    }
  }
  const used = [...new Set(t)].sort((a, b) => a - b);
  return { t: t.map((v) => used.indexOf(v)), cost: best };
}

const known = new WeakMap<Plan, Map<number, Lanes>>();

/** The ways of the plan's ties with faces `face` px wide. They need no heights, so the lanes' heights come out of them. */
export function lanesOf(p: Plan, face: number): Lanes {
  let kept = known.get(p);
  if (!kept) known.set(p, (kept = new Map()));
  let out = kept.get(face);
  if (!out) kept.set(face, (out = findLanes(p, face)));
  return out;
}

function findLanes(p: Plan, face: number): Lanes {
  const gaps = p.lines.map((l) => (l.length ? gapsOf(p, l, face) : []));
  const spots = new Map<string, { line: number; n: number; c: Column; g: Group; face: boolean }>();
  p.lines.forEach((l, line) => {
    let n = 0;
    for (const g of l) for (const c of g.cols) {
      if (c.skipper) spots.set(c.skipper, { line, n, c, g, face: true });
      for (const id of c.cards) spots.set(id, { line, n, c, g, face: false });
      n++;
    }
  });
  const middle = (c: Column) => Math.round(c.x + INSET + face / 2);
  /** The first column under a fleet's name: a line leaves its face at the left of the one that comes in. */
  const named = (s: { c: Column; g: Group }) => !!s.g.fleet && !s.g.skipper && !s.g.more && s.g.cols[0] === s.c;
  const nets = new Map<string, Net>();
  const ways: Way[] = [];
  /** The nets into a face from above, by its Skipper. */
  const into = new Map<string, Net[]>();
  for (const [from, to] of p.ties) {
    const b = spots.get(to);
    const a = spots.get(from);
    if (!b || (!b.face && b.c.skipper === from) || (from !== p.admiral && !a?.face)) continue;
    let net = nets.get(from);
    if (!net) {
      const x = a ? (named(a) ? middle(a.c) - 14 : Math.round(Math.min(a.c.x + INSET + face + 10, a.c.x + a.c.w - 22))) : Math.round(p.x + p.w / 2);
      nets.set(from, (net = { from, line: a?.line ?? 0, admiral: !a, x, side: !!a && !named(a), pass: new Map() }));
    }
    let port = 0;
    if (b.face) {
      const list = into.get(to) ?? [];
      if (!list.includes(net)) into.set(to, [...list, net]);
      const k = into.get(to)!.indexOf(net);
      // The first comes in at the middle, others left of it, clear of the name and of the line that goes out.
      port = middle(b.c) - (k ? Math.min(26, 14 * (k + (named(b) ? 1 : 0))) : 0);
    }
    const inside = !!a && a.g === b.g && b.g.skipper === from;
    ways.push({ net, to, lane: inside ? -1 : b.face || b.line >= net.line ? b.line : b.line + 1, port, gap: null, right: false, beside: false });
  }

  // The gap beside each agent: the nearer one that has room.
  for (const w of ways) {
    const s = spots.get(w.to)!;
    if (s.face) continue;
    const down = w.lane === s.line || w.lane < 0;
    let least = Infinity;
    for (const right of [false, true]) {
      const gap = gaps[s.line][s.n + (right ? 1 : 0)];
      const taken = ways.some((o) => o !== w && o.to === w.to && o.gap === gap);
      const c = (full(gap, w.net) ? 500 : 0) + (down && gap.shut ? 1000 : 0) + (taken ? 30 : 0) + Math.abs(gap.one - w.net.x) * 0.02 + (right ? 2 : s.c.skipper ? 200 : 0) - (gap.nets.has(w.net) ? 20 : 0);
      if (c < least) [least, w.gap, w.right] = [c, gap, right];
    }
    w.beside = !w.right && !!s.c.skipper;
    const side = w.right ? -1 : 1;
    const had = w.gap!.nets.get(w.net);
    w.gap!.nets.set(w.net, had === undefined || had === side ? side : 0);
  }

  // One pass for each net through each line between its face and its children: the one with the shortest way.
  const endX = (w: Way) => w.gap?.one ?? w.port;
  for (const net of nets.values()) {
    const own = ways.filter((w) => w.net === net && w.lane >= 0);
    if (!own.length) continue;
    for (const dir of [1, -1]) {
      const beyond = (lane: number) => own.filter((w) => (w.lane - lane) * dir > 0);
      let at = net.x;
      for (let lane = net.line; beyond(lane).length; lane += dir) {
        const line = dir > 0 ? lane : lane - 1;
        const here = [at, ...own.filter((w) => w.lane === lane).map(endX)];
        const there = beyond(lane).map(endX);
        const longer = (xs: number[], x: number) => Math.max(0, Math.min(...xs) - x, x - Math.max(...xs));
        let pass: Gap | null = null;
        let least = Infinity;
        for (const g of gaps[line]) {
          const c = longer(here, g.one) + longer(there, g.one) + (g.cuts ? 150 : 0) + (full(g, net) ? 2000 : 0) + (g.shut ? 5000 : 0) + Math.abs(g.one - at) * 0.01;
          if (c < least) [least, pass] = [c, g];
        }
        if (!pass!.nets.has(net)) pass!.nets.set(net, 0);
        net.pass.set(line, pass!);
        at = pass!.one;
      }
    }
  }

  // The tracks in each gap: a net to the left column's rows at the left, one to the right column's at the right.
  const orders = new Map<Gap, Net[]>();
  for (const g of gaps.flat()) if (g.nets.size) orders.set(g, [...g.nets].sort((a, b) => a[1] - b[1]).map(([net]) => net));
  const shift = new Map<Gap, number>();
  const settle = () => {
    for (const [g, list] of orders) {
      const k = list.length;
      const step = k > 1 ? Math.min(k > 2 ? CLOSE : TRACK, (g.hi - g.lo) / (k - 1)) : 0;
      const first = Math.min(Math.max(g.lo, g.one + (shift.get(g) ?? 0) - ((k - 1) * step) / 2), g.hi - (k - 1) * step);
      list.forEach((net, i) => g.x.set(net, first + i * step));
    }
    let cost = 0;
    const tracks = p.lines.map((_, lane) => {
      const runs = new Map<Net, { ups: number[]; downs: number[] }>();
      const add = (net: Net, side: "ups" | "downs", x: number) => {
        let r = runs.get(net);
        if (!r) runs.set(net, (r = { ups: [], downs: [] }));
        if (!r[side].includes(x)) r[side].push(x);
      };
      for (const w of ways) {
        if (w.lane >= 0 && w.net.line === lane) add(w.net, w.net.admiral ? "ups" : "downs", w.net.x);
        if (w.lane === lane) add(w.net, w.gap && spots.get(w.to)!.line < lane ? "ups" : "downs", w.gap ? w.gap.x.get(w.net)! : w.port);
      }
      for (const net of nets.values()) {
        const down = net.pass.get(lane);
        const up = net.pass.get(lane - 1);
        if (down) add(net, "downs", down.x.get(net)!);
        if (up) add(net, "ups", up.x.get(net)!);
      }
      const { t, cost: c } = assign([...runs.values()]);
      cost += c;
      return new Map([...runs.keys()].map((net, i) => [net, t[i]]));
    });
    return { cost, tracks };
  };
  let best = settle();
  // Two nets that change places from one line to the next would run beside each other: they change places in a gap.
  for (const [g, list] of orders) {
    for (let i = 1; i < list.length && best.cost >= CLASH; i++) {
      if (g.nets.get(list[i - 1])! < 0 && g.nets.get(list[i])! > 0) continue;
      const swap = () => ([list[i - 1], list[i]] = [list[i], list[i - 1]]);
      swap();
      const next = settle();
      if (next.cost < best.cost) best = next;
      else swap();
    }
  }
  // Or the tracks of a gap move a little.
  for (const g of orders.keys()) for (const by of [-10, 10]) {
    if (best.cost < CLASH) break;
    const was = shift.get(g) ?? 0;
    shift.set(g, by);
    const next = settle();
    if (next.cost < best.cost) best = next;
    else shift.set(g, was);
  }
  if (orders.size) best = settle();
  const counts = best.tracks.map((t) => Math.max(0, ...[...t.values()].map((v) => v + 1)));
  return { ways, tracks: best.tracks, counts, heights: counts.map((n) => Math.max(LANE, 2 * PAD + (n - 1) * TRACK)) };
}

type Pt = { x: number; y: number };
interface Box { x: number; y: number; w: number; h: number }

/** The ways as path data, by `from>to`. `tops`: each line's top; `inner`: the way inside a ground, under its top. */
export function drawLanes(l: Lanes, tops: number[], inner: number, cards: Map<string, Box>, faces: Map<string, Box>): Map<string, string> {
  const out = new Map<string, string>();
  const trackY = (net: Net, lane: number) => Math.round(tops[lane] - (l.heights[lane] + (l.counts[lane] - 1) * TRACK) / 2) + l.tracks[lane].get(net)! * TRACK;
  const rows = new Map<string, Net[]>();
  for (const w of l.ways) {
    const f = faces.get(w.net.from);
    const r = cards.get(w.to);
    if (!f || !r) continue;
    const { net } = w;
    const pts: Pt[] = net.admiral
      ? [{ x: net.x, y: f.y + f.h - 4 }]
      : net.side
        ? [{ x: f.x + f.w * 0.75, y: f.y + f.h / 2 }, { x: net.x, y: f.y + f.h / 2 }]
        : [{ x: net.x, y: f.y + f.h * 0.4 }];
    let x = net.x;
    let y = tops[net.line] + inner;
    if (w.lane >= 0) {
      y = trackY(net, net.line);
      for (let lane = net.line; lane !== w.lane; ) {
        const next = lane < w.lane ? lane + 1 : lane - 1;
        const gx = net.pass.get(Math.min(lane, next))!.x.get(net)!;
        pts.push({ x, y }, { x: gx, y });
        [x, y, lane] = [gx, trackY(net, next), next];
      }
    }
    pts.push({ x, y });
    const face = faces.get(w.to);
    if (face) pts.push({ x: w.port, y }, { x: w.port, y: face.y + face.h * 0.4 });
    else {
      const gx = w.gap!.x.get(net)!;
      // Two nets to one side of one row end apart.
      const key = `${w.to} ${w.right}`;
      const list = rows.get(key) ?? [];
      rows.set(key, [...list, net]);
      const ry = r.y + [14, 24, 4][Math.min(2, list.length + (w.beside ? 1 : 0))];
      pts.push({ x: gx, y }, { x: gx, y: ry }, { x: w.right ? r.x + r.w : r.x, y: ry });
    }
    out.set(`${net.from}>${w.to}`, orth(pts));
  }
  return out;
}

/** A right-angle path through `pts`, each corner rounded by up to `r`. Repeated and straight-through points drop out. */
export function orth(pts: Pt[], r = 8): string {
  const p = pts.filter((q, i) => i === 0 || q.x !== pts[i - 1].x || q.y !== pts[i - 1].y);
  const k = p.filter((q, i) => i === 0 || i === p.length - 1 || !((p[i - 1].x === q.x && q.x === p[i + 1].x) || (p[i - 1].y === q.y && q.y === p[i + 1].y)));
  let d = `M${k[0].x} ${k[0].y}`;
  for (let i = 1; i < k.length - 1; i++) {
    const a = k[i - 1];
    const b = k[i];
    const c = k[i + 1];
    const l1 = Math.hypot(b.x - a.x, b.y - a.y);
    const l2 = Math.hypot(c.x - b.x, c.y - b.y);
    const rr = Math.min(r, l1 / 2, l2 / 2);
    d += `L${b.x + ((a.x - b.x) / l1) * rr} ${b.y + ((a.y - b.y) / l1) * rr}Q${b.x} ${b.y} ${b.x + ((c.x - b.x) / l2) * rr} ${b.y + ((c.y - b.y) / l2) * rr}`;
  }
  const z = k[k.length - 1];
  return `${d}L${z.x} ${z.y}`;
}
