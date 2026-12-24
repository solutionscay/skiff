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
import type { GPlan, Graph, Placed } from "../missionLayout.ts";
import { drawLanes, INSET, LANE, lanesOf, MARGIN, orth, type Tie } from "./lanes.ts";

/** The least width of a column, and the widest. A column with no agents takes `CALM` of a full one. */
const MIN_W = 196;
const MAX_W = 300;
const CALM = 0.74;
/** Between two grounds in a line: connectors run down there. Between two lines and under Admiral: a lane (lanes.ts). */
const GAP = MARGIN;
/** Above the strip, and above the first line when nobody stands over it. */
const STRIP_GAP = 20;
/** The strip of projects with nothing: the least room beside the last line, and the least width on its own. */
const STRIP_SIDE = 340;
const STRIP_MIN = 880;

export const PLAN_H = 20;
/** A folded agent. */
export const LINE_H = 28;
const LINE_TILE_GAP = 6;
/** From a column's left edge to its agents under a Skipper: the rail runs between. */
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
  gap: number;
}
const LARGE: Size = { admiral: 152, face: 112, top: 42, gap: 16 };
const NORMAL: Size = { admiral: 108, face: 76, top: 34, gap: 10 };
const SMALL: Size = { admiral: 76, face: 56, top: 26, gap: 10 };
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
  /** The connectors, the crew's own first. */
  ties: Tie[];
}

const weight = (c: Column) => (c.cards.length ? 1 : CALM);
const units = (cols: Column[]) => cols.reduce((n, c) => n + weight(c), 0);

/** The crew's own connectors, then the ledger's. Admiral's to a Skipper of a fleet is the fleet Skipper's line to it: one line into each face. */
function tiesOf(admiral: string | null, groups: Group[], ledger: Tie[]): Tie[] {
  const out: Tie[] = [];
  const over = new Map<string, string>();
  for (const g of groups) for (const c of g.cols) {
    const owner = c.key === g.fleet ? admiral : (g.skipper ?? admiral);
    if (c.skipper && owner) {
      out.push([owner, c.skipper]);
      over.set(c.skipper, owner);
    }
  }
  const seen = new Set(out.map(String));
  for (const [from, to] of ledger) {
    const tie: Tie = [from === admiral ? (over.get(to) ?? from) : from, to];
    if (!seen.has(String(tie))) out.push(tie);
    seen.add(String(tie));
  }
  return out;
}

/** The lines, the columns and their widths, from the data and the width alone. `ledger`: the hand-offs and the tasks to draw. */
export function planGraph(g: Graph, width: number, ledger: Tie[] = []): Plan {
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
    left = MARGIN;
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
  return { width, admiral: g.admiral, ties: tiesOf(g.admiral, groups, ledger), lines, x: w ? x0 : strip?.x ?? 0, w: w || (strip?.w ?? width), quiet, strip };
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
  /** The lane above each line. */
  lanes: number[];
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
  const lanes = lanesOf(p, size.face).heights;
  // Admiral's card ends where the first lane starts. With nobody to draw a line from, the first line starts under a small space.
  const alone = !p.lines.some((l) => columns(l).some((c) => c.skipper));
  const top = (p.admiral ? size.admiral + 22 : 0) + (p.admiral ? (lanes[0] ?? LANE) : alone ? STRIP_GAP : lanes[0]);
  const total = top + lines.reduce((a, b) => a + b, 0) + lanes.slice(1).reduce((a, b) => a + b, 0) + (p.strip && !p.strip.side ? m.strip + (lines.length ? STRIP_GAP : 0) : 0);
  return { size, folded, heads, lanes, lines, top, total };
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
  const { size, folded, heads, lanes, lines, top, total } = choose(p, m, room);
  const out: Placed = { cards: new Map(), clusters: new Map(), grounds: [], plans: [], faces: new Map(), at: new Map(), folded: new Set(), strip: null, face: size.face, name: size.top + size.face + FACE_TEXT, routes: new Map(), w: p.width, h: Math.max(total, room) };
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
  const tops: number[] = [];
  p.lines.forEach((l, i) => {
    if (i) y += lanes[i];
    tops.push(y);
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
          out.cards.set(c.skipper, { x: c.x + 8, y: faceY - 4, w: c.w - 18, h: size.face + FACE_TEXT + m.text(c.key) + 8 });
          out.at.set(c.skipper, { owner: c.key === g.fleet ? null : g.skipper, rail: null });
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
            out.at.set(id, { owner: g.skipper, rail });
            ty += h + (line ? LINE_TILE_GAP : size.gap);
          }
        }
      });
    }
    y += lines[i];
  });
  if (p.strip) {
    const h = p.strip.side ? lines[lines.length - 1] : m.strip;
    out.strip = { x: p.strip.x, y: p.strip.side ? y - h : lines.length ? y + STRIP_GAP : top, w: p.strip.w, h };
  }
  out.routes = drawLanes(lanesOf(p, size.face), tops, Math.round(size.top / 2) - 2, out.cards, out.faces);
  return out;
}

/** The connector from `from`, a face, to `to`, a face or an agent, as path data. `null` when the board has none. A Skipper's line to its own agents runs down its rail; lanes.ts has the others. */
export function route(p: Placed, from: string, to: string): string | null {
  const rail = p.at.get(to)?.rail;
  const r = p.cards.get(to);
  if (rail?.owner !== from || !r) return p.routes.get(`${from}>${to}`) ?? null;
  return orth([{ x: rail.x, y: rail.y }, { x: rail.x, y: r.y + 14 }, { x: r.x, y: r.y + 14 }]);
}
