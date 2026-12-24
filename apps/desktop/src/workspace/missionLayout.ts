/**
 * Mission control's graph, the pure part: its types, the keys' moves on the
 * board, the key map and the view math. No DOM, no state, no imports, so
 * tests run it as it is. The Crew view's layout and connectors are in
 * missionControl/grid.ts. All lengths are in unzoomed px: the board scales
 * the whole world by the app zoom.
 */

export interface GPlan {
  uid: string;
  title: string;
  /** Its cards, in cluster order. */
  cards: string[];
  done: number;
}
/** A project cluster, or Other. `skipper`: its project Skipper's session id. */
export interface GProject {
  /** `project:<name>`. */
  key: string;
  name: string;
  skipper: string | null;
  cards: string[];
  plans: GPlan[];
}
interface GFleet {
  /** `fleet:<name>`. */
  key: string;
  name: string;
  skipper: string | null;
  projects: GProject[];
}
export interface Graph {
  /** The Skiff agent's session id. */
  admiral: string | null;
  fleets: GFleet[];
  /** The projects in no fleet, then Other when it has sessions. */
  projects: GProject[];
}
export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}
/** A project's column or a fleet's ground. `rule`: a line parts it from the column before it. */
interface Cluster extends Rect {
  rule?: boolean;
}
interface PlanBox extends Rect {
  key: string;
  plan: GPlan;
}
/** The surface behind a fleet's columns, or behind the projects in no fleet. `label`: it names its fleet, which has no Skipper to do so. */
interface Ground extends Rect {
  key: string;
  fleet: string | null;
  label: boolean;
}
/** How a connector reaches a face or an agent: its line of columns, the Skipper over it, its own Skipper's rail, the gutter at its column's left edge. */
export interface At {
  line: number;
  owner: string | null;
  rail: { owner: string; x: number; y: number } | null;
  gutter: number;
}
export interface Placed {
  /** Every card by id: sessions, Skippers and Admiral. */
  cards: Map<string, Rect>;
  /** Each project's column and each fleet's ground, by key. */
  clusters: Map<string, Cluster>;
  grounds: Ground[];
  plans: PlanBox[];
  /** Admiral's face and each Skipper's. A card not here is an agent's. */
  faces: Map<string, Rect>;
  at: Map<string, At>;
  /** The agents that show as one line. */
  folded: Set<string>;
  /** The projects with nothing. */
  strip: Rect | null;
  /** The size of a Skipper's face: a project's badge takes the same space. */
  face: number;
  /** Each line's two runs: Admiral's above the grounds, a Skipper's inside them. */
  buses: { top: number; inner: number }[];
  /** The x of the runs between the lines, in the left margin. */
  trunk: number;
  w: number;
  h: number;
}

export const emptyPlaced = (): Placed => ({ cards: new Map(), clusters: new Map(), grounds: [], plans: [], faces: new Map(), at: new Map(), folded: new Set(), strip: null, face: 0, buses: [], trunk: 0, w: 0, h: 0 });

// ---- The view: scroll and zoom ----

export interface View {
  x: number;
  y: number;
  z: number;
}
export const ZOOM_MIN = 0.4;
export const ZOOM_MAX = 2;

/** The view in its limits: a board that fits stands at the top, in the middle; a bigger one stops at its edges. `w`, `h`: the board, unzoomed. */
export function clampView(v: View, w: number, h: number, vw: number, vh: number): View {
  const x = w * v.z <= vw ? (vw - w * v.z) / 2 : Math.min(0, Math.max(vw - w * v.z, v.x));
  return { x, y: Math.min(0, Math.max(vh - h * v.z, v.y)), z: v.z };
}

/** The zoom changed by `f` between its limits, with the board's point under (px, py) held there. */
export function zoomView(v: View, f: number, px: number, py: number): View {
  const z = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v.z * f));
  return { x: px - ((px - v.x) * z) / v.z, y: py - ((py - v.y) * z) / v.z, z };
}

/** The least scroll that shows all of `r`, `margin` px inside the viewport. An `r` too big for it shows its start. */
export function reveal(v: View, r: Rect, vw: number, vh: number, margin = 16): View {
  const axis = (at: number, start: number, len: number, room: number) => {
    const a = start * v.z + at;
    const b = a + len * v.z;
    if (a < margin || len * v.z > room - margin * 2) return at + margin - a;
    return b > room - margin ? at + room - margin - b : at;
  };
  return { x: axis(v.x, r.x, r.w, vw), y: axis(v.y, r.y, r.h, vh), z: v.z };
}

/** Where a `w` × `h` tick for an off-screen `r` sits: at the edge of the viewport, toward it. `null` when `r` shows at all. */
export function edgeTick(v: View, r: Rect, vw: number, vh: number, w = 10, h = w): { x: number; y: number } | null {
  const sx = r.x * v.z + v.x;
  const sy = r.y * v.z + v.y;
  const sw = r.w * v.z;
  const sh = r.h * v.z;
  if (sx + sw > 0 && sx < vw && sy + sh > 0 && sy < vh) return null;
  return { x: Math.max(0, Math.min(vw - w, sx + sw / 2 - w / 2)), y: Math.max(0, Math.min(vh - h, sy + sh / 2 - h / 2)) };
}

// ---- The keys' moves on the board ----

export type Dir = "up" | "down" | "left" | "right";
const mid = (r: Rect) => ({ x: r.x + r.w / 2, y: r.y + r.h / 2 });

/**
 * The card an arrow lights: the nearest card in `dir` on the board. A card
 * counts when its near edge is past the middle of the lit card. Its score is
 * the gap along `dir` plus 3 × the gap across it. The gap across is measured
 * from `at`, the line that a run of moves keeps: the column for Up/Down, the
 * row for Left/Right. A card on that line has no gap across. `null`: no card
 * that way, so the light stays.
 */
export function navMove(cards: Map<string, Rect>, from: string, dir: Dir, at: { x: number; y: number }): string | null {
  const a = cards.get(from);
  if (!a) return null;
  const v = dir === "up" || dir === "down";
  const s = dir === "down" || dir === "right" ? 1 : -1;
  const lo = (r: Rect) => (v ? r.y : r.x);
  const hi = (r: Rect) => (v ? r.y + r.h : r.x + r.w);
  const middle = v ? mid(a).y : mid(a).x;
  const line = v ? at.x : at.y;
  let best: string | null = null;
  let score = Infinity;
  for (const [id, b] of cards) {
    const near = s > 0 ? lo(b) : hi(b);
    if (id === from || (near - middle) * s <= 0) continue;
    const along = Math.max(0, (near - (s > 0 ? hi(a) : lo(a))) * s);
    const start = v ? b.x : b.y;
    const across = Math.max(0, start - line, line - (start + (v ? b.w : b.h)));
    if (along + 3 * across < score) [best, score] = [id, along + 3 * across];
  }
  return best;
}

/** The card nearest the point `p`, center to point. `inside`: only cards in that box. `null`: no such card. */
export function navNearest(cards: Map<string, Rect>, p: { x: number; y: number }, inside?: Rect): string | null {
  let best: string | null = null;
  let d = Infinity;
  for (const [id, r] of cards) {
    if (inside && (r.x < inside.x || r.y < inside.y || r.x + r.w > inside.x + inside.w || r.y + r.h > inside.y + inside.h)) continue;
    const e = Math.hypot(mid(r).x - p.x, mid(r).y - p.y);
    if (e < d) [best, d] = [id, e];
  }
  return best;
}

// ---- Keys ----

export type BoardCommand =
  | Dir
  | "go"
  | "go-alt"
  | "go-max"
  | "fit"
  | "zoom-in"
  | "zoom-out"
  | "close"
  | "clear-search"
  | "search"
  | "next-waiting"
  | "panel"
  | "menu"
  | "settings" | "usage"
  | "skipper"
  | "view"
  | "page-back" | "page-fwd" | "end";

const ACTIONS: Record<string, BoardCommand> = {
  palette: "search",
  "mission-control": "close",
  maximize: "go-max",
  "focus-mode": "view",
  "next-waiting": "next-waiting",
  ledger: "panel",
  "project-menu": "menu",
  settings: "settings",
  usage: "usage",
  "skiff-agent": "skipper",
  "session-next": "down",
  "session-prev": "up",
  "list-project": "left",
  "list-back": "right",
};

/**
 * What a key does on the board. `action`: the app action the key maps to,
 * when it maps to one. `inSearch`: the keys are in the search field, where
 * Left, Right, Home and End move the caret. `searchText`: the search
 * has text. Esc in the search, or with text in it, clears the search and
 * gives the keys back to the board; else it closes. Shift+Enter, Page Up,
 * Page Down and End mean something on the Recorder only. `+` takes Shift on
 * most layouts, so Shift does not stop it. `null`: not the board's key.
 */
export function boardCommand(key: string, action: string | null, inSearch: boolean, searchText: boolean, mods: { ctrl: boolean; shift: boolean; alt: boolean; meta: boolean }): BoardCommand | null {
  if (action && ACTIONS[action]) return ACTIONS[action];
  if (key === "Escape") return searchText || inSearch ? "clear-search" : "close";
  if (key === "Enter") return mods.shift && !mods.ctrl && !mods.alt && !mods.meta ? "go-alt" : "go";
  if (key === "+" && !inSearch && !mods.ctrl && !mods.alt && !mods.meta) return "zoom-in";
  if (mods.ctrl || mods.shift || mods.alt || mods.meta) return null;
  if (key === "ArrowDown") return "down";
  if (key === "ArrowUp") return "up";
  if (inSearch) return null;
  if (key === "ArrowRight") return "right";
  if (key === "ArrowLeft") return "left";
  if (key === "Home") return "fit";
  if (key === "=") return "zoom-in";
  if (key === "-") return "zoom-out";
  if (key === "PageUp") return "page-back";
  if (key === "PageDown") return "page-fwd";
  if (key === "End") return "end";
  return null;
}

/**
 * Type to search: a key that is not the board's own and types one character
 * goes into the search. Ctrl, Alt and ⌘ chords stay the app's and the
 * terminal's. Space types nothing worth a search, and `=`, `+` and `-` keep
 * their zoom on the board; in the search they type.
 */
export function typesIntoSearch(key: string, mods: { ctrl: boolean; alt: boolean; meta: boolean }): boolean {
  if (mods.ctrl || mods.alt || mods.meta) return false;
  if ([...key].length !== 1) return false;
  return !/^[\s=+-]$/.test(key);
}

/**
 * The Hosts' boards, one under the other in Host order: each frame's box, and
 * the offset of its graph. One board alone has no frame.
 */
export const HOST_HEAD = 40;
export const HOST_PAD = 12;
export const HOST_GAP = 20;
export function hostFrameLayout(graphs: { w: number; h: number }[], framed = graphs.length > 1) {
  if (!framed) return graphs.map((g) => ({ box: { x: 0, y: 0, w: g.w, h: g.h }, dx: 0, dy: 0 }));
  let y = HOST_PAD;
  return graphs.map((g) => {
    const box = { x: HOST_PAD, y, w: g.w + 2 * HOST_PAD, h: HOST_HEAD + Math.max(HOST_HEAD, g.h) + HOST_PAD };
    y += box.h + HOST_GAP;
    return { box, dx: HOST_PAD, dy: HOST_HEAD };
  });
}

/** Shares the height among the Hosts' boards: each gets its least, then the first ones open up. The rest goes to the last. */
export function shareHeight(boards: { open: number; least: number }[], room: number): number[] {
  let extra = Math.max(0, room - boards.reduce((n, b) => n + b.least, 0));
  return boards.map((b, i) => {
    const more = i === boards.length - 1 ? extra : Math.min(extra, Math.max(0, b.open - b.least));
    extra -= more;
    return b.least + more;
  });
}
