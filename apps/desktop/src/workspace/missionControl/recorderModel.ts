/**
 * The Recorder's model (#306): the Ledger's units, the sessions, a window
 * and now, to lanes, rows, bars and links. It draws nothing and reads no
 * state: the caller passes it all, so the page test runs it alone. Words stay
 * out: rows carry ids, and recorder.ts picks the catalog lines.
 *
 * The window follows the FM Flight Recorder model. Its day view starts at the
 * first work and grows to the right, so early work stays in place. The
 * Recorder grows it continuously: now walks right and slows, and the scale
 * eases a little on each frame, with no steps. That is how the Recorder
 * follows now ("grow"). 15m, 1h and 4h stay "the last N", with N fixed while
 * time passes.
 */
import type { SessionInfo } from "../../platform/types";
import type { Entry } from "../ledgerStore";
import type { Look, State, Unit } from "../ledgerModel";

// ---- The window ----

const SEC = 1000;
const MIN = 60 * SEC;
const HOUR = 60 * MIN;

/** The shortest and the longest window. */
export const MIN_LEN = MIN;
export const MAX_LEN = 7 * 24 * HOUR;

/**
 * The window. `len`: its length, less the pad. `at`: the time at its end,
 * less the pad. `follow`: it ends at now, and `at` is now on each draw.
 */
export interface Win {
  len: number;
  at: number;
  follow: boolean;
  /**
   * It grows from a start toward now: from the first work today, or from the
   * reach. `regrow` sets `len` and `at` from now on each draw.
   */
  grow?: Grow;
}

/** Where a growing window starts: the first work today, or the reach (all rows). */
export type Grow = "today" | "all";

/** The room after the window's end, so the end labels of working bars fit: 6% of the length, at least 30 s. */
export const pad = (len: number) => Math.max(30 * SEC, 0.06 * len);

/** What the window covers now: start and end in ms. */
export function range(w: Win, now: number): { start: number; end: number } {
  const at = w.follow && !w.grow ? now : w.at;
  return { start: at - w.len, end: at + pad(w.len) };
}

/** "The last N", following. */
export const lastN = (len: number, now: number): Win => ({ len: clampLen(len), at: now, follow: true });

const clampLen = (len: number) => Math.min(MAX_LEN, Math.max(MIN_LEN, len));

/** The room after now in a growing window: 1 min, plus 15% of the time since the start. */
const GROW_ROOM = MIN;
const GROW_SHARE = 0.15;
/** The room before the start, as a share of the window, so the first bar does not touch the edge. */
const GROW_LEAD = 0.02;
/** The longest growing window. Past it, the window keeps this length and follows now. */
export const GROW_MAX = 24 * HOUR;

/** A window that grows from its start toward now. */
export const growing = (grow: Grow): Win => ({ len: MIN_LEN, at: 0, follow: true, grow });

/**
 * A growing window at `now`. It starts at `start`, less a small lead, and
 * ends 1 min plus 15% of the time since the start after now. So now walks
 * right and slows toward 87% of the window, and the scale changes smoothly
 * with time: no steps. At 24 h it keeps that length and follows now, with
 * now where the growth left it.
 */
export function regrow(w: Win, now: number, start: number): Win {
  if (!w.grow) return w;
  const span = Math.max(0, now - start);
  const capped = Math.min(span, (GROW_MAX - GROW_ROOM) / (1 + GROW_SHARE));
  const total = capped * (1 + GROW_SHARE) + GROW_ROOM;
  const from = now - capped - GROW_LEAD * total;
  // range() adds the pad after `at`: split the total into the length and its pad (both sides meet at 530 s).
  const len = total >= 530 * SEC ? total / 1.06 : total - 30 * SEC;
  return { len, at: from + len, follow: true, grow: w.grow };
}
/**
 * A window after a move: an end at now, past it, or within 10% of the
 * length from now follows. `back`: the person moved it back, so it stops
 * following, unless it cannot go back further. No end before the reach's
 * start plus the length, unless the reach is shorter than the window.
 */
export function settle(w: Win, now: number, reachStart: number, back = false): Win {
  const len = clampLen(w.len);
  const at = Math.min(now, Math.max(w.at, Math.min(now, reachStart + len)));
  if (at >= now || (!back && at >= now - 0.1 * len)) return { len, at: now, follow: true };
  return { len, at, follow: false };
}

/** The window moved by `ms`: back when negative. A move back stops following; a move toward now follows again within 10%. */
export const pan = (w: Win, ms: number, now: number, reachStart: number): Win =>
  settle({ ...w, at: (w.follow ? now : w.at) + ms }, now, reachStart, ms < 0);

/** The window `f` times as long. A following window keeps following; another keeps its middle. */
export function zoom(w: Win, f: number, now: number, reachStart: number): Win {
  const len = clampLen(w.len * f);
  if (w.follow) return { len, at: now, follow: true };
  return settle({ len, at: w.at + (len - w.len) / 2, follow: false }, now, reachStart);
}

/** A window from `start` to `end`, as a drag on the navigator picks it. */
export const between = (start: number, end: number, now: number, reachStart: number): Win =>
  settle({ len: Math.max(MIN_LEN, end - start), at: Math.max(start, end), follow: false }, now, reachStart);

export type Preset = "15m" | "1h" | "4h" | "today" | "all";
export const PRESETS: Preset[] = ["15m", "1h", "4h", "today", "all"];
const PRESET_LEN: Partial<Record<Preset, number>> = { "15m": 15 * MIN, "1h": HOUR, "4h": 4 * HOUR };

/**
 * A preset. From a window that holds now, 15m, 1h and 4h give the last N and
 * follow; from one in the past they keep its end. Today and All grow: from the
 * first work today, or from the reach, toward now.
 */
export function preset(p: Preset, w: Win, now: number, reachStart: number): Win {
  if (p === "today" || p === "all") return growing(p);
  const len = PRESET_LEN[p]!;
  const { start, end } = range(w, now);
  if (w.follow || (start <= now && now <= end)) return lastN(len, now);
  return settle({ len, at: w.at, follow: false }, now, reachStart);
}

/** The preset the window matches, for the tab mark. `null`: none. */
export function presetOf(w: Win): Preset | null {
  if (w.grow) return w.grow;
  const near = (a: number, b: number) => Math.abs(a - b) < SEC;
  for (const p of ["15m", "1h", "4h"] as const) if (near(w.len, PRESET_LEN[p]!)) return p;
  return null;
}

/** The round steps of the axis, shortest first. */
export const STEPS = [5, 10, 15, 30].map((s) => s * SEC)
  .concat([1, 2, 5, 10, 15, 30].map((m) => m * MIN))
  .concat([1, 2, 3, 4, 6].map((h) => h * HOUR));

/** The shortest round step that gives eight labels or fewer over `span` ms. Past 6 h, the 6 h step or a multiple of a day. */
export function tickStep(span: number): number {
  for (const s of STEPS) if (span / s <= 8) return s;
  const day = 24 * HOUR;
  return span / 6 / HOUR <= 8 ? 6 * HOUR : Math.ceil(span / day / 8) * day;
}

/**
 * The tick times in [start, end] for `step`. `offset`: the zone's offset in
 * ms east of UTC, so hour steps fall on the local hour.
 */
export function ticks(start: number, end: number, step: number, offset = 0): number[] {
  const out: number[] = [];
  for (let at = Math.ceil((start + offset) / step) * step - offset; at <= end; at += step) out.push(at);
  return out;
}

/** A bar's least width in px: 4 at 1 h or less, 8 at 4 h or more, in steps between. */
export function minBar(span: number): number {
  if (span <= HOUR) return 4;
  if (span >= 4 * HOUR) return 8;
  return 4 + Math.round((4 * (span - HOUR)) / (3 * HOUR));
}

/** A duration as its parts: seconds under a minute, minutes under an hour, else hours and minutes. */
export function durParts(ms: number): { h: number; m: number; s: number } {
  const secs = Math.max(0, Math.round(ms / SEC));
  if (secs < 60) return { h: 0, m: 0, s: secs };
  const mins = Math.floor(secs / 60);
  return { h: Math.floor(mins / 60), m: mins % 60, s: 0 };
}

/** How often a following window redraws: max(1 s, N / 600). */
export const tickEvery = (len: number) => Math.max(SEC, len / 600);

// ---- Lanes and rows ----

/** How a bar fills. */
export type BarKind = "pending" | "working" | "idle" | "waiting" | "need" | "done" | "failed" | "span";
/** How the link from the rail to the row draws, weakest first after "quiet". */
export type LinkKind = "quiet" | "held" | "dotted" | "solid" | "waiting";
const LINK_RANK: Record<LinkKind, number> = { quiet: 0, held: 1, dotted: 2, solid: 3, waiting: 4 };
/** The strongest of two links: waiting over working over idle and done. */
export const strongest = (a: LinkKind, b: LinkKind) => (LINK_RANK[b] > LINK_RANK[a] ? b : a);

/** A chip after the bar. Words come from recorder.ts by id. */
export type Chip = "failed" | "interrupted" | "unobserved" | "gone" | "elsewhere" | "reported" | "flushed";

export type RowKind = "request" | "handoff" | "inbound" | "task" | "fold";

export interface Row {
  key: string;
  kind: RowKind;
  /** The Host block the row is in: its key, "" with one Host. */
  host: string;
  lane: string;
  /** The tree step under the lane head: 1 for a run's head or a lone task, 2 for its rows. */
  depth: number;
  r: Entry;
  /** The Ledger's look of a task or a hand-off: its state and pane. */
  look: Look | null;
  st: State;
  /** The run this row belongs to: its head's uid, or a lone task's own. */
  run: string;
  /** The pane chip: the session while the pane exists, else the short id. `null`: no chip. */
  pane: { session: SessionInfo | null; id: string } | null;
  samePane: boolean;
  bar: { start: number; end: number; kind: BarKind };
  /** The amber band, now only: a state in NEED on open work. */
  band: boolean;
  link: LinkKind;
  /** The rail above this row, shared by every row under it in the lane. */
  rail: LinkKind;
  /** The need state whose word ends the bar, while open. */
  need: State | null;
  stalled: boolean;
  chips: Chip[];
  /** "N of M reported" on a head with hand-offs. */
  reported: { count: number; total: number } | null;
  result: boolean;
  /** A folded run: its task count. */
  count?: number;
  /** The run is finished, so it can fold to one line. */
  finished: boolean;
  /** A wait, for the session's words: the program's kind and message. */
  wait: { cause: string | null; kind: string | null; msg: string | null } | null;
  /** The commit the task names, from `commit_ref`. `null`: none, or an older Host. */
  commit: string | null;
  /** The sends into its pane, from the ledger's deliveries. 0: unknown, from an older Host. */
  sends: number;
}

export type LaneKind = "admiral" | "fleet" | "project";

export interface LaneSeed {
  /** The ledger owner: "grand", a project, or "fleet:<name>". */
  owner: string;
  /** The Skippers list's word for the live Skipper, read in its Host. */
  word?: { key: string; text: string } | null;
  kind: LaneKind;
  name: string;
  /** The live Skipper, if one runs. */
  session: SessionInfo | null;
}

export interface Lane extends LaneSeed {
  /** The Host block: its key, "" with one Host. */
  host: string;
  rows: Row[];
  /** It has open work, so the live rule shows it open. */
  open: boolean;
  /** The rollup a folded head shows. */
  waiting: number;
  working: number;
}

export interface RecorderInput {
  units: Unit[];
  /** The Skippers in tree order: Admiral, each fleet Skipper with its projects', then the other projects'. */
  seeds: LaneSeed[];
  session: (id: string) => SessionInfo | undefined;
  now: number;
  /** The Host block's key: it starts each key, so two Hosts' rows never meet. "" with one Host. */
  host?: string;
}

const ms = (s: string | null | undefined) => (s ? Date.parse(s) : NaN);

/** Where a bar ends: a done row at `updated_at` (Decision 3), open work at now. */
export function barEnd(r: Entry, now: number): number {
  return r.state === "done" ? ms(r.updated_at) : now;
}

/** A task's bar, link, band and chips by the state table. */
export function taskMarks(l: Look, now: number): Pick<Row, "bar" | "band" | "link" | "need" | "stalled" | "chips" | "wait"> {
  const r = l.r;
  const s = l.pane;
  const start = ms(r.sent_at);
  const end = barEnd(r, now);
  const chips: Chip[] = [];
  const out = (kind: BarKind, link: LinkKind, band = false, need: State | null = null) => ({
    bar: { start, end, kind }, band, link, need, chips,
    stalled: kind === "working" && !!s?.program_status?.stalled,
    wait: band && s ? { cause: s.waiting_cause ?? null, kind: s.program_status?.kind ?? null, msg: s.program_status?.msg ?? null } : null,
  });
  if (r.elsewhere) {
    chips.push("elsewhere");
    return r.state === "done" ? out("done", held(r)) : out(r.state === "pending" ? "pending" : "idle", "dotted");
  }
  if (r.state === "done") {
    // Failed wins; a pane that went says so before the outcome it left.
    if (r.outcome === "failed") chips.push("failed");
    else if (r.gone_at) chips.push("gone");
    else if (r.outcome === "interrupted" || r.outcome === "unobserved") chips.push(r.outcome);
    if (!r.result_exists && r.flushed_at) chips.push("flushed");
    return out(r.outcome === "failed" ? "failed" : "done", held(r));
  }
  switch (l.st) {
    case "pending": return out("pending", "dotted");
    case "approval":
    case "blocked": return out("waiting", "waiting", true, l.st);
    case "interrupted":
    case "gone":
    case "exited": return out("need", "waiting", true, l.st);
    default: return s?.state === "working" ? out("working", "solid") : out("idle", "dotted");
  }
}

/** A done row's link: dotted grey while its result waits to be reported, else quiet. */
const held = (r: Entry): LinkKind => (r.reported_at ? "quiet" : "held");

/** A head's span: its `sent_at` to its `closed_at`, a done hand-off's `updated_at`, else now. */
function spanOf(r: Entry, now: number): { start: number; end: number; kind: BarKind } {
  const end = r.closed_at ? ms(r.closed_at) : r.state === "done" ? ms(r.updated_at) : now;
  return { start: ms(r.sent_at), end, kind: "span" };
}

/** A hand-off's link from its own row: out (sent) dotted, in work solid, done held or quiet; waiting when a task under it waits. */
function handoffLink(l: Look): LinkKind {
  const r = l.r;
  if ((l.kids ?? []).some((k) => k.st !== "done" && k.r.state !== "done" && WAITS_ON_YOU.has(k.st))) return "waiting";
  if (r.state === "done") return held(r);
  return r.state === "sent" ? "dotted" : "solid";
}

const WAITS_ON_YOU = new Set<State>(["approval", "blocked", "interrupted", "gone", "exited"]);

/** The key prefix of a Host block. */
const hk = (host: string) => (host ? `${host}|` : "");

function blank(kind: RowKind, host: string, lane: string, r: Entry, run: string, depth: number): Row {
  return {
    key: `${hk(host)}${kind}:${r.uid}`, kind, host, lane, depth, r, look: null, st: "sent", run: hk(host) + run, pane: null, samePane: false,
    bar: { start: ms(r.sent_at), end: ms(r.sent_at), kind: "span" }, band: false, link: "quiet", rail: "quiet",
    need: null, stalled: false, chips: [], reported: null, result: r.result_exists, finished: r.bucket === "finished", wait: null,
    commit: r.commit_ref?.trim() || null, sends: r.sends ?? 0,
  };
}

function taskRow(l: Look, host: string, lane: string, run: string, depth: number, prev: Entry | null, now: number, finished: boolean): Row {
  const r = l.r;
  const row = blank("task", host, lane, r, run, depth);
  Object.assign(row, taskMarks(l, now));
  row.look = l;
  row.st = l.st;
  row.finished = finished;
  row.pane = r.elsewhere || !r.pane_id ? null : { session: l.pane, id: r.pane_id };
  row.samePane = !!r.pane_id && !r.elsewhere && prev?.pane_id === r.pane_id;
  row.band = row.band && r.state !== "done";
  return row;
}

/** "N of M reported" over a head's hand-offs. `null`: it has none. */
function reportCount(kids: Look[]): Row["reported"] {
  const hs = kids.filter((k) => k.r.kind === "handoff");
  return hs.length ? { count: hs.filter((k) => !!k.r.reported_at).length, total: hs.length } : null;
}

/** The lanes and their rows, before folds. Rows in a lane keep the ledger's order. */
export function buildLanes(input: RecorderInput): Lane[] {
  const { units, seeds, now } = input;
  const host = input.host ?? "";
  const lanes = new Map<string, Lane>();
  const lane = (owner: string): Lane => {
    let l = lanes.get(owner);
    if (!l) {
      const kind: LaneKind = owner === "grand" ? "admiral" : owner.startsWith("fleet:") ? "fleet" : "project";
      l = { owner, kind, host, name: owner.startsWith("fleet:") ? owner.slice(6) : owner, session: null, rows: [], open: false, waiting: 0, working: 0 };
      lanes.set(owner, l);
    }
    return l;
  };
  for (const s of seeds) Object.assign(lane(s.owner), s);

  /** A hand-off's tasks, in the target's lane under a row with the hand-off's title. */
  const inbound = (h: Look, finished: boolean) => {
    const target = lane(h.r.project);
    const head = blank("inbound", host, target.owner, h.r, h.r.uid, 1);
    head.look = h;
    head.st = h.st;
    head.bar = spanOf(h.r, now);
    head.link = handoffLink(h);
    head.finished = finished;
    target.rows.push(head);
    let prev: Entry | null = null;
    for (const k of h.kids ?? []) {
      target.rows.push(taskRow(k, host, target.owner, h.r.uid, 2, prev, now, finished));
      prev = k.r;
    }
  };

  for (const u of units) {
    const finished = !!u.closed;
    const owner = lane(u.r.owner);
    if (u.look && u.r.kind === "task") {
      owner.rows.push(taskRow(u.look, host, owner.owner, u.r.uid, 1, null, now, finished));
      continue;
    }
    // A run with a head: the request line, then its rows.
    const kids = u.look ? [] : u.kids ?? [];
    const req = blank("request", host, owner.owner, u.r, u.r.uid, 1);
    req.look = u.look ?? null;
    req.st = u.st;
    req.bar = spanOf(u.r, now);
    req.finished = finished;
    req.reported = reportCount(kids);
    if (u.look) {
      // A lone hand-off: its request line, and its tasks in the target's lane.
      req.link = handoffLink(u.look);
      if (u.r.reported_at) req.chips.push("reported");
      owner.rows.push(req);
      inbound(u.look, finished);
      continue;
    }
    owner.rows.push(req);
    let prev: Entry | null = null;
    for (const k of kids) {
      if (k.r.kind === "handoff") {
        const row = blank("handoff", host, owner.owner, k.r, u.r.uid, 2);
        row.look = k;
        row.st = k.st;
        row.bar = spanOf(k.r, now);
        row.link = handoffLink(k);
        row.finished = finished;
        if (k.r.reported_at) row.chips.push("reported");
        owner.rows.push(row);
        inbound(k, finished);
        prev = null;
        continue;
      }
      owner.rows.push(taskRow(k, host, owner.owner, u.r.uid, 2, prev, now, finished));
      prev = k.r;
    }
    req.link = owner.rows.filter((x) => x.run === req.run && x !== req).reduce<LinkKind>((a, x) => strongest(a, x.link), "quiet");
    // A plan whose tasks are all done, not yet closed: its line ends where its last task ended, not at its own stamp.
    if (!u.r.closed_at && u.r.state === "done" && kids.length) {
      req.bar.end = Math.max(req.bar.start, ...owner.rows.filter((x) => x.run === req.run && x !== req).map((x) => x.bar.end));
    }
  }

  // Lane order: the seeds' order, then owners with no Skipper the tree knows, Admiral first.
  const order = seeds.map((s) => s.owner);
  const rest = [...lanes.keys()].filter((o) => !order.includes(o)).sort((a, b) => (a === "grand" ? -1 : b === "grand" ? 1 : a.localeCompare(b)));
  const out = [...order, ...rest].map((o) => lanes.get(o)!);
  for (const l of out) {
    // The rail above a row carries the strongest link of the rows under it.
    let rail: LinkKind = "quiet";
    for (let i = l.rows.length - 1; i >= 0; i--) {
      rail = strongest(rail, l.rows[i].link);
      l.rows[i].rail = rail;
    }
    // A lane stays open while its Skipper runs, or while it has open work or an open pane.
    l.open = (!!l.session && l.session.state !== "done") || l.rows.some((x) => !x.finished || livePane(x));
    l.waiting = l.rows.filter((x) => x.kind === "task" && x.band).length;
    l.working = l.rows.filter((x) => x.kind === "task" && x.bar.kind === "working").length;
  }
  // A hand-off into a lane with a wait: amber up through the sender's lane to Admiral.
  for (const l of out) {
    for (const x of l.rows) {
      if (x.kind !== "inbound" || x.link !== "waiting") continue;
      const from = lanes.get(x.r.owner);
      if (!from) continue;
      for (const y of from.rows) if (y.r.uid === x.r.uid || y.run === hk(host) + x.r.parent) y.rail = "waiting";
    }
  }
  return out;
}

/** The row's pane is still an open session: it has not exited. */
export const livePane = (x: Row) => !!x.pane?.session && x.pane.session.state !== "done";

/**
 * The row is at rest, so it draws dimmed in place: a done or idle task, a
 * finished head, a folded run. A wait, work, a failure and pending work draw
 * at full strength.
 */
export function quiet(x: Row): boolean {
  if (x.kind === "fold") return true;
  if (x.kind === "task") return x.bar.kind === "idle" || x.bar.kind === "done";
  return x.finished || x.st === "done";
}

/** The lane head is at rest: its Skipper is idle or gone, and no row of the lane works or waits. */
export const quietLane = (l: Lane) =>
  (!l.session || l.session.state === "idle" || l.session.state === "done") && !l.working && !l.waiting;

/** A lane's key in the folds and the lines: its Host block and owner. */
export const laneKey = (l: { host: string; owner: string }) => `${hk(l.host)}${l.owner}`;

/** The folds the person made, until the view closes. `runs` clears when the window follows again. */
export interface Folds {
  /** Lanes the person folded (false) or opened (true), by `laneKey`. */
  lanes: Map<string, boolean>;
  /** Finished runs the person opened. */
  runs: Set<string>;
}

/** A visible line: a Host block's head, a lane head or a row. */
export type Line =
  | { kind: "host"; key: string; host: string }
  | { kind: "lane"; key: string; lane: Lane; folded: boolean }
  | { kind: "row"; key: string; lane: Lane; row: Row };

/**
 * The lines on screen. Only closed work folds: a lane folds to its head when
 * its Skipper does not run and it has no open work and no run with an open pane; a
 * finished run folds to one line at its time when none of its panes is still
 * open. An open row stays in place, dimmed when at rest. The person's folds win.
 */
export function visibleLines(lanes: Lane[], folds: Folds): Line[] {
  const out: Line[] = [];
  // A run with an open pane in any lane stays unfolded: its sessions are still there.
  const live = new Set(lanes.flatMap((l) => l.rows).filter((x) => x.kind === "task" && livePane(x)).map((x) => x.run));
  for (const l of lanes) {
    const folded = !(folds.lanes.get(laneKey(l)) ?? (l.open || l.rows.some((x) => live.has(x.run))));
    out.push({ kind: "lane", key: `lane:${laneKey(l)}`, lane: l, folded: folded && l.rows.length > 0 });
    if (folded) continue;
    const done = new Set<string>();
    for (const x of l.rows) {
      if (!x.finished || live.has(x.run) || folds.runs.has(x.run) || (x.kind === "task" && x.depth === 1)) {
        out.push({ kind: "row", key: x.key, lane: l, row: x });
        continue;
      }
      if (done.has(x.run)) continue;
      done.add(x.run);
      const run = l.rows.filter((y) => y.run === x.run);
      const head = run[0];
      const fold: Row = {
        ...head, key: `fold:${laneKey(l)}:${x.run}`, kind: "fold", depth: 1, pane: null, samePane: false, band: false,
        bar: { start: head.bar.start, end: Math.max(...run.map((y) => y.bar.end)), kind: "span" },
        // A hand-off's tasks are in the target's lane: the count reads the run in every lane.
        count: lanes.flatMap((y) => y.rows).filter((y) => y.run === x.run && y.kind === "task").length, chips: [], need: null, stalled: false,
      };
      out.push({ kind: "row", key: fold.key, lane: l, row: fold });
    }
  }
  return out;
}

// ---- The next wait ----

/** The needs, most urgent first: the Ledger's order. */
export const URGENT: State[] = ["approval", "blocked", "interrupted", "gone", "exited"];

/** The task rows that need the person now, most urgent first, then in send order. */
export function needRows(lanes: Lane[]): Row[] {
  return lanes.flatMap((l) => l.rows).filter((x) => x.kind === "task" && x.band)
    .sort((a, b) => URGENT.indexOf(a.st) - URGENT.indexOf(b.st) || a.r.id - b.r.id);
}

// ---- State spans: what the open view saw ----

/** The state a task's bar shows, as its history counts it: work, a wait, or rest. */
export type SegKind = "working" | "waiting" | "idle";

/** One state of a task from `from` on. `known`: the open view saw it start; else it was there when the view opened. */
export interface Seg {
  kind: SegKind;
  from: number;
  known: boolean;
}

/** A task's state for its history. `null`: not one the history counts (pending, done, failed). */
export function segKind(x: Row): SegKind | null {
  if (x.kind !== "task") return null;
  if (x.band || x.bar.kind === "waiting") return "waiting";
  if (x.bar.kind === "working") return "working";
  if (x.bar.kind === "idle" || x.bar.kind === "need") return "idle";
  return null;
}

/**
 * Each task's states since the view opened, by row key (Decision 4: in
 * memory only). A task the view first sees gets one state from its send: it
 * was there when the view opened (`opening`), so its start is not known, or
 * it came while the view was open. A change adds a state from `now`. A task
 * that ends keeps its history. Nothing is stored past the view.
 */
export function trackStates(prev: ReadonlyMap<string, Seg[]>, rows: Row[], now: number, opening: boolean): Map<string, Seg[]> {
  const out = new Map<string, Seg[]>();
  for (const x of rows) {
    if (x.kind !== "task") continue;
    const k = segKind(x);
    const h = prev.get(x.key);
    if (!h) {
      if (k) out.set(x.key, [{ kind: k, from: x.bar.start, known: !opening }]);
    } else out.set(x.key, k && h[h.length - 1].kind !== k ? [...h, { kind: k, from: now, known: true }] : h);
  }
  return out;
}

/**
 * The spans a bar draws over its own color, up to `end`. An open task: each
 * past state that differs from the state now, so the bar reads work, the
 * wait, then work again, each at its true length. An ended task: only its
 * waits. With no history the bar keeps one color.
 */
export function spansOf(h: Seg[] | undefined, x: Row, end: number): { kind: SegKind; from: number; to: number }[] {
  if (!h) return [];
  const now = segKind(x);
  const out: { kind: SegKind; from: number; to: number }[] = [];
  for (let i = 0; i < h.length; i++) {
    const s = h[i];
    const last = i === h.length - 1;
    if (now ? last || s.kind === now : s.kind !== "waiting") continue;
    const from = Math.max(s.from, x.bar.start);
    const to = Math.min(last ? end : h[i + 1].from, end);
    if (to > from) out.push({ kind: s.kind, from, to });
  }
  return out;
}

/** How long the task has waited, when the open view saw the wait start. `null`: not waiting, or it waited before the view opened. */
export function waitAge(h: Seg[] | undefined, now: number): number | null {
  const s = h?.[h.length - 1];
  return s && s.kind === "waiting" && s.known ? now - s.from : null;
}
