/**
 * The Recorder's model (#306): the Host's session state log, the live
 * sessions, a window and now, to lanes and their state bars. One lane for
 * each session: Admiral's and each Skipper scope's lane holds each of its
 * sessions one after the other, and each worker agent session has its own.
 * It draws nothing and reads no state: the caller passes it all, so the page
 * test runs it alone. Words stay out: lanes carry ids and states, and
 * recorder.ts picks the catalog lines.
 *
 * The window follows the FM Flight Recorder model. Its day view starts at the
 * first work and grows to the right, so early work stays in place. The
 * Recorder grows it continuously: now walks right and slows, with no steps.
 * That is how the Recorder follows now ("grow"). 15m, 1h and 4h stay "the
 * last N", with N fixed while time passes.
 *
 * The lanes do not jump while the person reads them. The set of lanes is the
 * sessions that overlap the window (`laneSet`), worked out again only when
 * the person moves the window and in the once-a-minute sweep while it
 * follows. A session that starts joins the set (`joinSet`) and no lane
 * leaves then. Lanes keep the tree's order, and workers their start order,
 * so a new session appends at the end of its group.
 */
import type { SessionInfo } from "../../platform/types";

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


// ---- The log ----

/** A session of the Host's log (`session_log@1`): an id and its `started_at` name it. */
export interface LogSession {
  id: string;
  started_at: number;
  ended_at?: number | null;
  /** `admiral`, `skipper:<scope>`, or absent for a worker. */
  actor?: string | null;
  agent?: string | null;
  name?: string | null;
  cwd: string;
  project?: string | null;
}

/** One change of a session's state in the log. */
export interface LogTransition {
  session: string;
  at: number;
  /** `start`, `working`, `waiting`, `idle`, `shell` or `exit`; a newer Host can add others. */
  state: string;
  cause?: string | null;
  kind?: string | null;
  msg?: string | null;
  code?: number | null;
}

/** The `session_log` reply. */
export interface SessionLog {
  host_id?: string;
  sessions: LogSession[];
  transitions: LogTransition[];
  truncated?: boolean;
}

// ---- States ----

/** A state a bar draws. */
export type LaneState = "working" | "waiting" | "idle" | "shell";
const STATES = new Set<string>(["working", "waiting", "idle", "shell"]);

/** A state from `at` on. `exit` ends the session. A wait carries its cause, and a reported one its kind and message. */
export interface Point {
  at: number;
  state: LaneState | "exit";
  cause?: string | null;
  kind?: string | null;
  msg?: string | null;
}

/** Which state wins a merge: waiting over working over idle over shell. */
const RANK: Record<LaneState, number> = { shell: 0, idle: 1, working: 2, waiting: 3 };

/** The same state, cause and kind: a new message alone is no change, as in the log. */
const same = (a: Point, b: Point) => a.state === b.state && (a.cause ?? null) === (b.cause ?? null) && (a.kind ?? null) === (b.kind ?? null);

/** A run's key: a restored session keeps its id and has a new start. */
export const runKey = (id: string, started: number) => `${id}@${started}`;

/**
 * A live session's state as a point at `at`. `shell`: the agent exited and
 * the shell runs in front (the caller reads it from the session).
 */
export function livePoint(s: SessionInfo, at: number, shell: boolean): Point {
  if (s.state === "done") return { at, state: "exit" };
  if (shell) return { at, state: "shell" };
  if (s.state === "waiting") {
    const cause = s.waiting_cause ?? null;
    const report = cause === "report";
    return { at, state: "waiting", cause, kind: report ? s.program_status?.kind ?? null : null, msg: report ? s.program_status?.msg ?? null : null };
  }
  return { at, state: s.state === "working" ? "working" : "idle" };
}

/** Adds a state the open view saw to a run's list, when it differs from the last one. Nothing follows an exit. */
export function track(seen: Map<string, Point[]>, key: string, p: Point): void {
  const list = seen.get(key);
  if (!list) {
    seen.set(key, [p]);
    return;
  }
  const last = list[list.length - 1];
  if (last.state !== "exit" && !same(last, p)) list.push(p);
}

// ---- Lanes ----

/** One session on a lane: from its start to its exit, or to now while it runs. */
export interface Run {
  key: string;
  id: string;
  start: number;
  /** Its exit; `null` while it runs. */
  end: number | null;
  /** It ended with the daemon (`lost`): a dotted end. */
  lost: boolean;
  /** Its states, oldest first. */
  points: Point[];
}

export type LaneKind = "admiral" | "fleet" | "project" | "other" | "worker";

export interface Lane {
  /** Unique over every Host: the Host block, then the scope or the worker's run. */
  key: string;
  /** The Host block: its key, "" with one Host. */
  host: string;
  kind: LaneKind;
  /** Its group: the key of the head lane over it. A head is its own group. */
  group: string;
  /** The group's place in the tree's order. */
  order: number;
  /** A head's Skipper scope: "grand", a project, or "fleet:<name>". `null`: a worker or Other. */
  scope: string | null;
  /** A head's name; a worker's name as the log keeps it. */
  name: string;
  /** The program a worker ran, from the log. */
  agent: string | null;
  /** A worker's session id. */
  id: string | null;
  runs: Run[];
  /** The session that runs on the lane now. */
  live: SessionInfo | null;
  /** The scope has a Skipper in the data, so the head shows a face. */
  face: boolean;
  /** A worker that a ledger task joins: it sits before the workers with none. */
  tasked: boolean;
}

/** A head in the tree's order: Admiral, each fleet with its projects, the other projects. */
export interface Group {
  scope: string;
  kind: "admiral" | "fleet" | "project";
  name: string;
}

export interface LaneInput {
  /** The Host block's key: it starts each lane key. "" with one Host. */
  host?: string;
  /** The log for the window, and when it was read. `null`: the Host has none. */
  log: SessionLog | null;
  asOf: number;
  /** The live sessions. */
  live: SessionInfo[];
  /** Sessions the open view saw that are gone from the list now. */
  gone?: SessionInfo[];
  /** The states the open view saw, by run key. */
  seen: ReadonlyMap<string, Point[]>;
  /** When the view opened: with no log, a lane starts there. */
  opened: number;
  groups: Group[];
  /** The project of a folder. `known`: the Host's mapping in the log. */
  projectOf: (cwd: string, known: string | null) => string | null;
  /** The program is a known agent. */
  isAgent: (program: string | null | undefined) => boolean;
  /** The live session runs or ran an agent. */
  liveAgent: (s: SessionInfo) => boolean;
  /** Session ids a ledger task joins. */
  tasked: ReadonlySet<string>;
  /** The Host's ledger tasks: a worker sits under the owner of the newest task joined to it. */
  tasks?: readonly TaskIn[];
  /** Admiral's name. */
  admiral: string;
}

/** The key prefix of a Host block. */
const hk = (host: string) => (host ? `${host}|` : "");

const isHead = (l: Lane) => l.kind !== "worker";
const first = (l: Lane) => l.runs[0]?.start ?? 0;

/**
 * The tree's order: the groups in order, each head first, then its workers
 * with a task, then those with none, each oldest first. Never by state or name.
 */
export function byTree(a: Lane, b: Lane): number {
  return a.order - b.order || Number(isHead(b)) - Number(isHead(a)) || Number(b.tasked) - Number(a.tasked) || first(a) - first(b) || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
}

/**
 * Every lane the data can show, in the tree's order: a head for each group,
 * a lane for each Skipper scope with its sessions one after the other, and
 * one for each worker agent session. A plain shell gets none.
 */
export function buildLanes(inp: LaneInput): Lane[] {
  const host = inp.host ?? "";
  const pre = hk(host);
  type Info = { run: Run; actor: string | null; agent: string | null; name: string | null; cwd: string; project: string | null; live: SessionInfo | null };
  const infos = new Map<string, Info>();
  const byId = new Map<string, Info[]>();
  const add = (info: Info) => {
    infos.set(info.run.key, info);
    const list = byId.get(info.run.id) ?? [];
    list.push(info);
    byId.set(info.run.id, list);
  };
  for (const s of inp.log?.sessions ?? []) {
    add({
      run: { key: runKey(s.id, s.started_at), id: s.id, start: s.started_at, end: s.ended_at ?? null, lost: false, points: [] },
      actor: s.actor ?? null, agent: s.agent ?? null, name: s.name ?? null, cwd: s.cwd, project: s.project ?? null, live: null,
    });
  }
  for (const list of byId.values()) list.sort((a, b) => a.run.start - b.run.start);
  // A transition belongs to the session with its id and the newest start at or before it.
  for (const tr of inp.log?.transitions ?? []) {
    const list = byId.get(tr.session);
    if (!list) continue;
    let info: Info | null = null;
    for (const x of list) if (x.run.start <= tr.at) info = x;
    if (!info) continue;
    if (tr.state === "exit") {
      info.run.end ??= tr.at;
      info.run.lost = tr.cause === "lost";
    } else if (STATES.has(tr.state)) {
      info.run.points.push({ at: tr.at, state: tr.state as LaneState, cause: tr.cause ?? null, kind: tr.kind ?? null, msg: tr.msg ?? null });
    }
  }
  const gone = new Set((inp.gone ?? []).map((s) => runKey(s.id, s.started_at)));
  for (const s of [...inp.live, ...(inp.gone ?? [])]) {
    const key = runKey(s.id, s.started_at);
    let info = infos.get(key);
    if (!info) {
      // With no log, the view knows a session's states from the time it opened.
      const start = inp.log ? s.started_at : Math.max(s.started_at, inp.opened);
      info = { run: { key, id: s.id, start, end: null, lost: false, points: [] }, actor: null, agent: null, name: null, cwd: s.cwd, project: null, live: null };
      add(info);
    }
    if (!gone.has(key)) info.live = s;
    if (s.coordinator) info.actor = "admiral";
    else if (s.skipper) info.actor ??= `skipper:${s.skipper}`;
  }
  // The states the open view saw after the log was read.
  for (const info of infos.values()) {
    const points = info.run.points;
    for (const p of inp.seen.get(info.run.key) ?? []) {
      if (inp.log && p.at <= inp.asOf) continue;
      if (p.state === "exit") {
        info.run.end ??= p.at;
        break;
      }
      const last = points[points.length - 1];
      if (!last || (p.at >= last.at && !same(last, p))) points.push(p);
    }
  }

  const lanes = new Map<string, Lane>();
  const order = new Map(inp.groups.map((g, i) => [g.scope, i]));
  let extra = inp.groups.length;
  const head = (scope: string, kind: Group["kind"], name: string): Lane => {
    const key = `${pre}scope:${scope}`;
    let l = lanes.get(key);
    if (!l) {
      l = { key, host, kind, group: key, order: order.get(scope) ?? extra++, scope, name, agent: null, id: null, runs: [], live: null, face: kind !== "project", tasked: false };
      lanes.set(key, l);
    }
    return l;
  };
  for (const g of inp.groups) head(g.scope, g.kind, g.name);
  const other = (): Lane => {
    const key = `${pre}other`;
    let l = lanes.get(key);
    if (!l) {
      l = { key, host, kind: "other", group: key, order: Number.MAX_SAFE_INTEGER, scope: null, name: "", agent: null, id: null, runs: [], live: null, face: false, tasked: false };
      lanes.set(key, l);
    }
    return l;
  };
  // Ownership: the owner of the newest task joined to each run.
  const owner = new Map<string, { scope: string; sent: number }>();
  for (const tk of inp.tasks ?? []) {
    if (tk.kind !== "task" || !tk.pane_id) continue;
    const run = joinRun((byId.get(tk.pane_id) ?? []).map((x) => x.run), tk.pane_gen, tk.sent);
    if (!run) continue;
    const was = owner.get(run.key);
    if (!was || tk.sent >= was.sent) owner.set(run.key, { scope: tk.owner, sent: tk.sent });
  }
  const sorted = [...infos.values()].sort((a, b) => a.run.start - b.run.start);
  for (const info of sorted) {
    const { run, actor, live } = info;
    const scoped = actor === "admiral" ? "grand" : actor?.startsWith("skipper:") ? actor.slice("skipper:".length) : null;
    if (scoped) {
      const fleet = scoped.startsWith("fleet:");
      const l = head(scoped, scoped === "grand" ? "admiral" : fleet ? "fleet" : "project", scoped === "grand" ? inp.admiral : fleet ? scoped.slice("fleet:".length) : scoped);
      l.runs.push(run);
      l.face = true;
      if (live && live.state !== "done") l.live = live;
      continue;
    }
    const own = owner.get(run.key);
    const agentic = inp.isAgent(info.agent) || inp.tasked.has(run.id) || !!own || (!!live && inp.liveAgent(live));
    if (!agentic) continue;
    // Under the Skipper that owns its newest task; with none, under its project's Skipper by folder.
    const project = inp.projectOf(info.cwd, info.project);
    const g = (own && lanes.get(`${pre}scope:${own.scope}`)) || (project && lanes.get(`${pre}scope:${project}`)) || other();
    const key = `${pre}w:${run.key}`;
    lanes.set(key, { key, host, kind: "worker", group: g.key, order: g.order, scope: null, name: info.name ?? "", agent: info.agent, id: run.id, runs: [run], live, face: false, tasked: !!own });
  }
  return [...lanes.values()].sort(byTree);
}

// ---- The lane set ----

export const runEnd = (r: Run, now: number) => r.end ?? now;

/** The lane has a session whose interval overlaps `[start, end]`. A live session overlaps every window that holds now. */
export const overlaps = (l: Lane, start: number, end: number, now: number) => l.runs.some((r) => r.start <= end && runEnd(r, now) >= start);

/**
 * The lanes for a window: each lane with a session that overlaps it, and the
 * head of each group with a worker that does, so its workers keep their
 * place. No other.
 */
export function laneSet(lanes: Lane[], start: number, end: number, now: number): Set<string> {
  const out = new Set<string>();
  for (const l of lanes) {
    if (!overlaps(l, start, end, now)) continue;
    out.add(l.key);
    if (l.kind === "worker") out.add(l.group);
  }
  return out;
}

/** The set after a session starts: each lane that shows stays, and each lane that overlaps the window joins. None leaves. */
export function joinSet(prev: ReadonlySet<string>, lanes: Lane[], start: number, end: number, now: number): Set<string> {
  const out = new Set(prev);
  for (const k of laneSet(lanes, start, end, now)) out.add(k);
  return out;
}

/** The lanes of a set, in the tree's order. */
export const shownLanes = (lanes: Lane[], set: ReadonlySet<string>) => lanes.filter((l) => set.has(l.key));

/**
 * The lane that takes the light when the lit lane leaves: the lane above it
 * in its group that still shows, else its group's head. `null`: none shows.
 */
export function passLight(before: Lane[], set: ReadonlySet<string>, lit: string): string | null {
  const i = before.findIndex((l) => l.key === lit);
  if (i < 0) return null;
  const group = before[i].group;
  for (let j = i - 1; j >= 0; j--) if (before[j].group === group && set.has(before[j].key)) return before[j].key;
  return set.has(group) ? group : null;
}

// ---- Thin lanes ----

/** A worker lane's height, and a thin one's, in px at zoom 1. */
export const LANE_H = 20;
export const THIN_H = 10;
/** The workers go back to 20 px only with this many lanes to spare. */
const SPARE = 4;

/**
 * All workers go thin when more of them show than fit in the scroll view at
 * 20 px (`room`), and back only when they fit with four lanes to spare, so it
 * does not flip. The caller asks only when the set of lanes changes.
 */
export const thinNext = (prev: boolean, workers: number, room: number) => (prev ? workers + SPARE > room : workers > room);

// ---- Bars ----

/** A state span on a bar, in px from the window's start. */
export interface Seg {
  x0: number;
  x1: number;
  state: LaneState;
  from: number;
  to: number;
  cause: string | null;
  kind: string | null;
  msg: string | null;
}

/** A session's bar in the window: its place, its spans, and how it ends. */
export interface Bar {
  run: Run;
  x0: number;
  x1: number;
  segs: Seg[];
  /** It exited in the data. */
  ended: boolean;
  lost: boolean;
}

/** The first point after `at`, by binary search. */
function after(points: Point[], at: number): number {
  let lo = 0;
  let hi = points.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (points[mid].at <= at) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

/** A wait keeps at least this width in px. */
export const MIN_WAIT = 2;

/**
 * A session's bar at the window's scale. `tw`: the timeline's width in px.
 * `least`: a bar's least width (`minBar`). `margin`: px past each edge that
 * still draw, for a navigator drag. The bar starts at the session's start and
 * ends at its exit, else at now. A span narrower than 1 px merges into the
 * stronger neighbor; a wait is never merged away and keeps 2 px. `null`: the
 * session is not in the window.
 */
export function barOf(r: Run, start: number, end: number, now: number, tw: number, least: number, margin = 0): Bar | null {
  const stop = runEnd(r, now);
  const k = tw / Math.max(1, end - start);
  const x = (ms: number) => (ms - start) * k;
  const bx0 = x(r.start);
  const bx1 = Math.max(x(stop), bx0 + least);
  const lo = -margin;
  const hi = tw + margin;
  if (bx1 < lo || bx0 > hi) return null;
  const clip = (v: number) => Math.min(hi, Math.max(lo, v));
  const from = start - margin / k;
  const to = end + margin / k;
  const raw: Seg[] = [];
  const push = (p: Point | null, a: number, b: number) => {
    if (b < from || a > to) return;
    const state: LaneState = p && p.state !== "exit" ? p.state : "idle";
    raw.push({ x0: clip(x(a)), x1: clip(x(b)), state, from: a, to: b, cause: p?.cause ?? null, kind: p?.kind ?? null, msg: p?.msg ?? null });
  };
  const pts = r.points;
  // Before the first state the log holds: idle.
  if (!pts.length || pts[0].at > r.start) push(null, r.start, Math.min(stop, pts[0]?.at ?? stop));
  for (let i = Math.max(0, after(pts, Math.max(from, r.start)) - 1); i < pts.length; i++) {
    const a = Math.max(pts[i].at, r.start);
    if (a > to || a > stop) break;
    push(pts[i], a, Math.min(pts[i + 1]?.at ?? stop, stop));
  }
  const segs: Seg[] = [];
  for (let i = 0; i < raw.length; i++) {
    const s = raw[i];
    const prev = segs[segs.length - 1];
    if (s.state !== "waiting" && s.x1 - s.x0 < 1) {
      const next = raw[i + 1];
      if (prev && (!next || RANK[prev.state] >= RANK[next.state])) prev.x1 = Math.max(prev.x1, s.x1);
      else if (next) next.x0 = Math.min(next.x0, s.x0);
      else segs.push(s);
      continue;
    }
    if (prev && prev.state === s.state && prev.state !== "waiting" && prev.x1 >= s.x0 - 0.01) {
      prev.x1 = s.x1;
      prev.to = s.to;
      continue;
    }
    segs.push(s);
  }
  if (!segs.length) segs.push({ x0: clip(bx0), x1: clip(bx1), state: "idle", from: r.start, to: stop, cause: null, kind: null, msg: null });
  const last = segs[segs.length - 1];
  last.x1 = Math.max(last.x1, clip(bx1));
  for (const s of segs) if (s.state === "waiting") s.x1 = Math.max(s.x1, s.x0 + MIN_WAIT);
  return { run: r, x0: clip(bx0), x1: clip(bx1), segs, ended: r.end !== null, lost: r.lost };
}

/** A label is not drawn when less than this many px of it fit. */
export const MIN_LABEL = 24;

/** The lane's state now: its live session's last point. `null`: nothing runs on it. */
export function stateNow(l: Lane): Point | null {
  if (!l.live) return null;
  const key = runKey(l.live.id, l.live.started_at);
  const r = l.runs.find((x) => x.key === key);
  return r?.points[r.points.length - 1] ?? null;
}

// ---- Tasks ----

/**
 * A ledger row as the Recorder places it: the fields of the join and of its
 * span. The caller reads them from the Host's rows (`Entry`); the words and
 * the chips stay with the caller.
 */
export interface TaskIn {
  uid: string;
  kind: "task" | "handoff";
  /** Who sent it: "grand", a project, or "fleet:<name>". */
  owner: string;
  /** A hand-off's target scope. */
  project: string;
  pane_id: string | null;
  /** The session's `started_at` when it was sent. `null`: an older ledger. */
  pane_gen: number | null;
  sent: number;
  /** Its end: `updated_at` for a done task, `closed_at` for a hand-off. `null`: open, it ends at now. */
  end: number | null;
  /** Not delivered yet: a dotted bracket and tick. */
  pending: boolean;
  /** Its pane is on another daemon. */
  elsewhere: boolean;
  /** The plan it belongs to. */
  plan: string | null;
}

/**
 * The run a task joins: the session with its `pane_gen` as its start. With no
 * `pane_gen` (an older ledger), the newest run that started at or before the
 * send, else the first run, which started for it. `runs`: one id's runs.
 */
export function joinRun(runs: readonly Run[], gen: number | null, sent: number): Run | null {
  if (!runs.length) return null;
  if (gen !== null) return runs.find((r) => r.start === gen) ?? null;
  let out: Run | null = null;
  for (const r of runs) if (r.start <= sent && (!out || r.start > out.start)) out = r;
  return out ?? runs.reduce((a, b) => (b.start < a.start ? b : a));
}

/** A task's bracket: on a lane, with the lane its send tick comes from. */
export interface TaskMark {
  /** The Host block and the row: unique over every Host. */
  key: string;
  uid: string;
  kind: "task" | "handoff";
  /** The lane it draws on. */
  lane: string;
  /** The sender's lane: the send tick runs from it. `null`: no tick. */
  from: string | null;
  start: number;
  /** `null`: open, it ends at now. */
  end: number | null;
  pending: boolean;
  elsewhere: boolean;
  /** Its bracket line under the bar: 0, or 1 when it overlaps an earlier bracket. */
  level: number;
  plan: string | null;
  /** The first task of its plan: the plan's title leads its words. */
  planFirst: boolean;
}

/** A bracket's key: the Host block, then the row. */
export const markKey = (host: string, uid: string) => `${hk(host)}t:${uid}`;

/** The lane of a Skipper scope: "grand" is Admiral's. */
const scopeLane = (host: string, scope: string) => `${hk(host)}scope:${scope}`;

/**
 * Each task's bracket and its tick, from the same rows as the Ledger. A task
 * draws on the lane of the session it joins (`pane_id`, `pane_gen`), from
 * its send, or from the session's start when the session started for it. Its
 * tick comes from its owner's lane. A hand-off draws on its target Skipper's
 * lane, with a tick from Admiral's or the fleet Skipper's lane. An
 * `elsewhere` task, and a pending one with no session, draw on the owner's
 * lane with no tick. A task with no lane draws nothing. Two brackets that
 * overlap on one lane stack on two lines.
 */
export function placeTasks(lanes: readonly Lane[], tasks: readonly TaskIn[], host = ""): TaskMark[] {
  const keys = new Set(lanes.filter((l) => l.host === host).map((l) => l.key));
  const runsOf = new Map<string, { lane: string; run: Run }[]>();
  for (const l of lanes) {
    if (l.host !== host) continue;
    for (const r of l.runs) {
      const list = runsOf.get(r.id) ?? [];
      list.push({ lane: l.key, run: r });
      runsOf.set(r.id, list);
    }
  }
  const lane = (scope: string) => (keys.has(scopeLane(host, scope)) ? scopeLane(host, scope) : null);
  const out: TaskMark[] = [];
  for (const tk of tasks) {
    const base = { key: markKey(host, tk.uid), uid: tk.uid, kind: tk.kind, end: tk.end, pending: tk.pending, elsewhere: tk.elsewhere, level: 0, plan: tk.plan, planFirst: false };
    if (tk.kind === "handoff") {
      const on = lane(tk.project);
      if (on) out.push({ ...base, lane: on, from: lane(tk.owner), start: tk.sent });
      continue;
    }
    const list = tk.pane_id && !tk.elsewhere ? runsOf.get(tk.pane_id) ?? [] : [];
    const run = joinRun(list.map((x) => x.run), tk.pane_gen, tk.sent);
    const at = run ? list.find((x) => x.run === run)! : null;
    if (at) {
      const from = lane(tk.owner);
      out.push({ ...base, lane: at.lane, from: from === at.lane ? null : from, start: Math.max(tk.sent, run!.start) });
    } else if (tk.elsewhere || (tk.pending && !tk.pane_id)) {
      const on = lane(tk.owner);
      if (on) out.push({ ...base, lane: on, from: null, start: tk.sent });
    }
  }
  // The stack: in send order, a bracket that starts before the last one on line 0 ends takes line 1.
  const byLane = new Map<string, TaskMark[]>();
  for (const m of out) byLane.set(m.lane, [...(byLane.get(m.lane) ?? []), m]);
  for (const list of byLane.values()) {
    list.sort((a, b) => a.start - b.start || (a.uid < b.uid ? -1 : 1));
    let end0 = -Infinity;
    for (const m of list) {
      if (m.start >= end0) {
        m.level = 0;
        end0 = m.end ?? Infinity;
      } else m.level = 1;
    }
  }
  const firsts = new Map<string, TaskMark>();
  for (const m of out) if (m.plan && (!firsts.has(m.plan) || m.start < firsts.get(m.plan)!.start)) firsts.set(m.plan, m);
  for (const m of firsts.values()) m.planFirst = true;
  return out.sort((a, b) => a.start - b.start || (a.uid < b.uid ? -1 : 1));
}

/** A bracket at the window's scale, in px from the window's start. `open0`/`open1`: it runs past that edge. */
export interface BracketX {
  x0: number;
  x1: number;
  /** The send's x, for the tick. */
  at: number;
  open0: boolean;
  open1: boolean;
}

/**
 * A bracket's place: from its start to its end, else now, at least `least`
 * px wide (`minBar`), so a task of a few seconds shows. `null`: not in the
 * window. `margin`: px past each edge that still draw.
 */
export function bracketOf(m: Pick<TaskMark, "start" | "end">, start: number, end: number, now: number, tw: number, least: number, margin = 0): BracketX | null {
  const k = tw / Math.max(1, end - start);
  const a = (m.start - start) * k;
  const b = Math.max(((m.end ?? now) - start) * k, a + least);
  const lo = -margin;
  const hi = tw + margin;
  if (b < lo || a > hi) return null;
  return { x0: Math.max(lo, a), x1: Math.min(hi, b), at: a, open0: a < lo, open1: b > hi };
}

/** Labels on one lane, by x: each takes the room up to the next one or the window's end. None where less than 24 px fit. */
export function fitLabels<T extends { x: number }>(items: readonly T[], tw: number): (T & { room: number })[] {
  const sorted = [...items].sort((a, b) => a.x - b.x);
  const out: (T & { room: number })[] = [];
  for (let i = 0; i < sorted.length; i++) {
    const x = sorted[i].x;
    const room = Math.min(sorted[i + 1]?.x ?? tw, tw) - x;
    if (x >= 0 && room >= MIN_LABEL) out.push({ ...sorted[i], room });
  }
  return out;
}
