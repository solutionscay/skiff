/**
 * Mission control's Crew view, the pure part of the layout (no DOM): the crew
 * picture. Admiral stands on top. Each Skipper has a column, with its face on
 * top and its agents under it. A project with sessions and no Skipper has a
 * column too, with its badge in place of the face. A fleet is one ground
 * behind its columns, its own Skipper first; the projects in no fleet stand
 * on a ground of their own. The projects with nothing are one strip.
 *
 * The window's width makes the lines: all columns stand in one line while
 * each keeps its least width. Else a fleet starts a new line when it does not
 * fit, and the projects in no fleet stand together on theirs. A group wider
 * than a line goes on in the next.
 *
 * The height gives way in this order: the tallest columns fold their working
 * agents to one line, then every column, then the faces get smaller, then the
 * board scrolls. An agent that needs you or failed never folds. With room to
 * spare the faces grow, and the grounds take the rest.
 *
 * Three steps, so the DOM can measure between them: `planGraph` gives the
 * lines and the widths, the board measures its text at those widths, and
 * `layoutGraph` places all of it in the height it gets. All lengths are
 * unzoomed px.
 */
import type { GPlan, Graph, Placed, Rect } from "../missionLayout.ts";

/** The least width of a column, and the widest. A column with no agents takes `CALM` of a full one. */
const MIN_W = 196;
const MAX_W = 300;
const CALM = 0.74;
/** Between two grounds in a line, and between two lines. */
const GAP = 20;
const LINE_GAP = 20;
/** The left margin with more than one line: Admiral's trunk runs in it. */
const TRUNK = 20;
/** The strip of projects with nothing: the least room beside the last line, and the least width on its own. */
const STRIP_SIDE = 340;
const STRIP_MIN = 880;

export const PLAN_H = 20;
/** A folded agent. */
export const LINE_H = 28;
const LINE_TILE_GAP = 6;
/** From a column's left edge to its face, and to its agents under a Skipper: the rail runs between. */
const INSET = 14;
const INDENT = 30;
const TILE_RIGHT = 10;
/** From the face to the text under it, and from the text to the agents. */
const FACE_TEXT = 8;
const TEXT_TILES = 14;
const FOOT = 12;

/** The faces, the space above them and between open agents. */
interface Size {
  admiral: number;
  face: number;
  top: number;
  /** Under Admiral's face. */
  under: number;
  gap: number;
}
const LARGE: Size = { admiral: 152, face: 112, top: 42, under: 42, gap: 16 };
const NORMAL: Size = { admiral: 108, face: 76, top: 34, under: 40, gap: 10 };
const SMALL: Size = { admiral: 76, face: 56, top: 26, under: 28, gap: 10 };
/** From NORMAL (0) to LARGE (1). */
const grown = (k: number) => Object.fromEntries(Object.entries(NORMAL).map(([key, n]) => [key, Math.round(n + (LARGE[key as keyof Size] - n) * k)])) as unknown as Size;

/** A column: a Skipper with its agents, or a project with agents and no Skipper. */
export interface Column {
  /** `project:<name>`, or `fleet:<name>` for the fleet's own Skipper. */
  key: string;
  skipper: string | null;
  cards: string[];
  plans: GPlan[];
  x: number;
  w: number;
}
export interface Group {
  /** `fleet:<name>`, or null for the projects in no fleet. */
  fleet: string | null;
  /** The fleet's own Skipper, when it has one: its line reaches the others. */
  skipper: string | null;
  /** A group that goes on from the line above. */
  more: boolean;
  cols: Column[];
  x: number;
  w: number;
}
/** The projects with nothing, in board order: a fleet's together. */
export interface Quiet {
  fleet: string | null;
  keys: string[];
}
export interface Plan {
  width: number;
  admiral: string | null;
  lines: Group[][];
  /** The block that the lines fill: Admiral stands over its middle. */
  x: number;
  w: number;
  quiet: Quiet[];
  /** Where the strip goes: beside the last line, or under all lines. */
  strip: { x: number; w: number; side: boolean } | null;
}

const weight = (c: Column) => (c.cards.length ? 1 : CALM);
const units = (cols: Column[]) => cols.reduce((n, c) => n + weight(c), 0);

/** The lines, the columns and their widths, from the data and the width alone. */
export function planGraph(g: Graph, width: number): Plan {
  const quiet: Quiet[] = [];
  const groups: Group[] = [];
  const group = (fleet: string | null, skipper: string | null, projects: Graph["projects"]) => {
    const cols: Column[] = [];
    if (fleet && skipper) cols.push({ key: fleet, skipper, cards: [], plans: [], x: 0, w: 0 });
    const none: string[] = [];
    for (const p of projects) {
      if (p.skipper || p.cards.length) cols.push({ key: p.key, skipper: p.skipper, cards: p.cards, plans: p.plans, x: 0, w: 0 });
      else none.push(p.key);
    }
    if (none.length) quiet.push({ fleet, keys: none });
    if (cols.length) groups.push({ fleet, skipper, more: false, cols, x: 0, w: 0 });
  };
  for (const f of g.fleets) group(f.key, f.skipper, f.projects);
  group(null, null, g.projects);

  const need = (line: Group[]) => line.reduce((n, gr) => n + units(gr.cols) * MIN_W, 0) + Math.max(0, line.length - 1) * GAP;
  let lines: Group[][] = groups.length ? [groups] : [];
  let left = 0;
  if (groups.length && need(groups) > width) {
    left = TRUNK;
    const room = Math.max(MIN_W, width - left);
    lines = [[]];
    for (const gr of groups) {
      const line = lines[lines.length - 1];
      if (need([...line, gr]) <= room) {
        line.push(gr);
        continue;
      }
      if (line.length) lines.push([]);
      // A group wider than a line goes on in the next one.
      let part: Group = { ...gr, cols: [] };
      for (const c of gr.cols) {
        if (part.cols.length && need([{ ...part, cols: [...part.cols, c] }]) > room) {
          lines[lines.length - 1].push(part);
          lines.push([]);
          part = { ...gr, more: true, cols: [] };
        }
        part.cols.push(c);
      }
      lines[lines.length - 1].push(part);
    }
  }
  const room = Math.max(MIN_W, width - left);
  // One unit for every line, so the columns are one width on the whole board.
  const unit = lines.length ? Math.min(MAX_W, ...lines.map((l) => (room - (l.length - 1) * GAP) / l.reduce((n, gr) => n + units(gr.cols), 0))) : 0;
  const wide = (l: Group[]) => l.reduce((n, gr) => n + units(gr.cols) * unit, 0) + (l.length - 1) * GAP;
  const w = Math.max(0, ...lines.map(wide));
  const x0 = left + Math.max(0, (room - w) / 2);
  for (const l of lines) {
    let x = x0;
    for (const gr of l) {
      gr.x = x;
      for (const c of gr.cols) {
        c.x = x;
        c.w = weight(c) * unit;
        x += c.w;
      }
      gr.w = x - gr.x;
      x += GAP;
    }
  }
  const last = lines[lines.length - 1]?.at(-1);
  let strip: Plan["strip"] = null;
  if (quiet.length) {
    const free = last ? x0 + w - (last.x + last.w) : 0;
    // Beside the projects in no fleet only: a fleet's ground holds its own columns.
    if (last && !last.fleet && free >= STRIP_SIDE) strip = { x: last.x + last.w, w: free, side: true };
    else {
      const sw = Math.min(room, Math.max(w, STRIP_MIN));
      strip = { x: left + (room - sw) / 2, w: sw, side: false };
    }
  }
  // The ground of the last line runs to the block's end: no line stops in the dark.
  for (const l of lines) {
    const end = l[l.length - 1];
    if (end) end.w = x0 + w - end.x;
  }
  return { width, admiral: g.admiral, lines, x: w ? x0 : strip?.x ?? 0, w: w || (strip?.w ?? width), quiet, strip };
}

/** Where a column's agents stand. */
export const tileBox = (c: Column) => {
  const x = c.x + (c.skipper ? INDENT : INSET);
  return { x, w: c.x + c.w - TILE_RIGHT - x };
};

/** What the board measured at the plan's widths. */
export interface Sizes {
  /** The text under a column's face or badge. */
  text(key: string): number;
  /** An agent's card, open. */
  card(id: string): number;
  /** The card is one line in any case: at a prompt, idle or done. */
  line(id: string): boolean;
  /** The card can fold: it works. Not one that needs you or failed. */
  folds(id: string): boolean;
  strip: number;
  /** The width of Admiral's lines. */
  admiral: number;
}

interface Made {
  size: Size;
  /** The columns whose working agents are one line. */
  folded: Set<Column>;
  heads: number[];
  lines: number[];
  top: number;
  total: number;
}

const columns = (l: Group[]) => l.flatMap((g) => g.cols);

function columnBody(c: Column, m: Sizes, folded: boolean, gap: number): number {
  let h = c.plans.filter((p) => p.cards.length).length * PLAN_H;
  for (const id of c.cards) h += m.line(id) || (folded && m.folds(id)) ? LINE_H + LINE_TILE_GAP : m.card(id) + gap;
  return h;
}

function make(p: Plan, m: Sizes, size: Size, folded: Set<Column>): Made {
  const heads = p.lines.map((l) => size.top + size.face + FACE_TEXT + Math.max(0, ...columns(l).map((c) => m.text(c.key))) + TEXT_TILES);
  const lines = p.lines.map((l, i) => heads[i] + Math.max(0, ...columns(l).map((c) => columnBody(c, m, folded.has(c), size.gap))) + FOOT);
  if (p.strip?.side) lines[lines.length - 1] = Math.max(lines[lines.length - 1], m.strip);
  // With no Admiral, the first line starts at the top, under a small space.
  const top = p.admiral ? size.admiral + size.under : GAP;
  const total = top + lines.reduce((a, b) => a + b, 0) + Math.max(0, lines.length - 1) * LINE_GAP + (p.strip && !p.strip.side ? m.strip + (lines.length ? LINE_GAP : 0) : 0);
  return { size, folded, heads, lines, top, total };
}

const canFold = (c: Column, m: Sizes) => c.cards.some((id) => m.folds(id));
const allFolded = (p: Plan, m: Sizes) => new Set(p.lines.flatMap(columns).filter((c) => canFold(c, m)));

/** The height with everything open, and the least one. */
export function heights(p: Plan, m: Sizes): { open: number; least: number } {
  return { open: make(p, m, NORMAL, new Set()).total, least: make(p, m, SMALL, allFolded(p, m)).total };
}

/** The first step that fits `room`; the last one when none does. */
function choose(p: Plan, m: Sizes, room: number): Made {
  for (const k of [1, 0.75, 0.5, 0.25]) {
    const roomy = make(p, m, grown(k), new Set());
    if (roomy.total <= room) return roomy;
  }
  const folded = new Set<Column>();
  let made = make(p, m, NORMAL, folded);
  while (made.total > room) {
    // The tallest column of a line sets its height, so it folds first.
    let next: Column | null = null;
    let over = -Infinity;
    for (const l of p.lines) {
      for (const c of columns(l)) {
        if (folded.has(c) || !canFold(c, m)) continue;
        const h = columnBody(c, m, false, NORMAL.gap);
        if (h > over) [next, over] = [c, h];
      }
    }
    if (!next) break;
    folded.add(next);
    made = make(p, m, NORMAL, folded);
  }
  return made.total <= room ? made : make(p, m, SMALL, folded);
}

/** Places the whole board in `room` px of height. What does not fit scrolls. */
export function layoutGraph(p: Plan, m: Sizes, room: number): Placed {
  const { size, folded, heads, lines, top, total } = choose(p, m, room);
  const out: Placed = { cards: new Map(), clusters: new Map(), grounds: [], plans: [], faces: new Map(), at: new Map(), folded: new Set(), strip: null, face: size.face, buses: [], trunk: 0, w: p.width, h: Math.max(total, room) };
  // A single line takes the height that is left.
  const spare = Math.max(0, room - total);
  if (lines.length) lines[lines.length - 1] += spare;
  const mid = p.x + p.w / 2;
  if (p.admiral) {
    const x = Math.max(8, mid - size.admiral / 2);
    out.faces.set(p.admiral, { x, y: 16, w: size.admiral, h: size.admiral });
    out.cards.set(p.admiral, { x: x - 8, y: 8, w: Math.min(size.admiral + 44 + m.admiral, p.width - x), h: size.admiral + 14 });
  }
  let y = top;
  p.lines.forEach((l, i) => {
    out.buses.push({ top: y - 10, inner: y + size.top / 2 - 2 });
    for (const g of l) {
      const key = g.fleet ?? "loose";
      const rect = { x: g.x, y, w: g.w, h: lines[i] };
      out.grounds.push({ ...rect, key: g.more ? `${key}#${i}` : key, fleet: g.fleet, label: !!g.fleet && !g.skipper && !g.more });
      if (g.fleet && !g.more) out.clusters.set(g.fleet, rect);
      g.cols.forEach((c, n) => {
        if (c.key !== g.fleet) out.clusters.set(c.key, { x: c.x, y, w: c.w, h: lines[i], rule: !g.fleet && n > 0 });
        const faceY = y + size.top;
        const text = faceY + size.face + FACE_TEXT;
        if (c.skipper) {
          out.faces.set(c.skipper, { x: c.x + INSET, y: faceY, w: size.face, h: size.face });
          out.cards.set(c.skipper, { x: c.x + 4, y: faceY - 4, w: c.w - 8, h: size.face + FACE_TEXT + m.text(c.key) + 8 });
          out.at.set(c.skipper, { line: i, owner: c.key === g.fleet ? null : g.skipper, rail: null, gutter: c.x + 6 });
        }
        const rail = c.skipper ? { owner: c.skipper, x: c.x + INDENT - 11, y: text + m.text(c.key) + 4 } : null;
        const box = tileBox(c);
        let ty = y + heads[i];
        const inPlan = new Set(c.plans.flatMap((pl) => pl.cards));
        for (const pl of [...c.plans, null]) {
          const ids = pl ? pl.cards : c.cards.filter((id) => !inPlan.has(id));
          if (!ids.length) continue;
          if (pl) {
            out.plans.push({ key: `${c.key}:${pl.uid}`, plan: pl, x: box.x, y: ty, w: box.w, h: PLAN_H });
            ty += PLAN_H;
          }
          for (const id of ids) {
            const line = m.line(id) || (folded.has(c) && m.folds(id));
            const h = line ? LINE_H : m.card(id);
            if (line) out.folded.add(id);
            out.cards.set(id, { x: box.x, y: ty, w: box.w, h });
            out.at.set(id, { line: i, owner: g.skipper, rail, gutter: c.x + 6 });
            ty += h + (line ? LINE_TILE_GAP : size.gap);
          }
        }
      });
    }
    y += lines[i] + LINE_GAP;
  });
  if (p.strip) {
    const h = p.strip.side ? lines[lines.length - 1] : m.strip;
    out.strip = { x: p.strip.x, y: p.strip.side ? y - LINE_GAP - h : lines.length ? y : top, w: p.strip.w, h };
  }
  out.trunk = 9;
  return out;
}

type Pt = { x: number; y: number };

/** A right-angle path through `pts`, each corner rounded by up to `r`. Repeated and straight-through points drop out. */
function orth(pts: Pt[], r = 8): string {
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

const middle = (r: Rect): Pt => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });

/**
 * The connector from `from`, a face, to `to`, a face or an agent, as path
 * data. `null` when either is not placed.
 *
 * Admiral's lines leave the bottom of his face, run above a line of columns
 * and drop into a face. To a lower line they go down the trunk in the left
 * margin. A Skipper's line to its own agents runs down its rail. Its other
 * lines leave the side of its face and run inside the ground, above the
 * faces. An agent that is not its Skipper's is reached by the gutter at the
 * column's left edge, so no line crosses a name.
 */
export function route(p: Placed, from: string, to: string): string | null {
  const f = p.faces.get(from);
  const at = p.at.get(to);
  const r = p.cards.get(to);
  if (!f || !at || !r) return null;
  const face = p.faces.get(to);
  const end = face ? { x: face.x + face.w / 2, y: face.y + face.h * 0.3 } : { x: r.x, y: r.y + 14 };
  if (at.rail?.owner === from) return orth([{ x: at.rail.x, y: at.rail.y }, { x: at.rail.x, y: end.y }, end]);
  const src = p.at.get(from);
  const pts: Pt[] = [];
  let bus: number;
  let gutter = at.gutter;
  if (!src) {
    const a = { x: middle(f).x, y: f.y + f.h - 4 };
    bus = p.buses[at.line].top;
    pts.push(a, { x: a.x, y: p.buses[0].top });
    if (at.line) pts.push({ x: p.trunk, y: p.buses[0].top }, { x: p.trunk, y: bus });
  } else {
    const a = { x: f.x + f.w * 0.75, y: middle(f).y };
    const x = f.x + f.w + 10;
    bus = p.buses[at.line].inner;
    gutter += 3;
    pts.push(a, { x, y: a.y }, { x, y: p.buses[src.line].inner });
    if (at.line !== src.line) pts.push({ x: p.trunk + 5, y: p.buses[src.line].inner }, { x: p.trunk + 5, y: bus });
  }
  if (face) return orth([...pts, { x: end.x, y: bus }, end]);
  return orth([...pts, { x: gutter, y: bus }, { x: gutter, y: end.y }, end]);
}
