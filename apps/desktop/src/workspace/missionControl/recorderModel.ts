/**
 * The Recorder's model (#306): the Host's session state log, the live
 * sessions, a window and now, to lanes and their state bars. One lane for
 * each session: Admiral's and each Skipper scope's lane holds each of its
 * sessions one after the other, and each worker agent session has its own.
 * It draws nothing and reads no state: the caller passes it all, so the page
 * test runs it alone. Words stay out: lanes carry ids and states, and
 * recorder.ts picks the catalog lines.
 *
 * One view, as the FM Flight Recorder has it. The window is a length and an
 * end. It opens at the live edge and follows now at a fixed scale. The
 * navigator's strip shows a span of the reach, the session log's retention,
 * that the range control sets; the window moves, widens and narrows inside
 * it.
 *
 * The lanes do not jump while the person reads them. The set of lanes is the
 * sessions that overlap the window (`laneSet`), worked out again only when
 * the person moves the window and in the once-a-minute sweep while it
 * follows. A session that starts joins the set (`joinSet`) and no lane
 * leaves then. Lanes keep the tree's order, and workers their start order,
 * so a new session appends at the end of its group.
 */
import type { SessionInfo } from "../../platform/types";
import type { Entry } from "../ledgerStore";

// ---- The window ----

const SEC = 1000;
const MIN = 60 * SEC;
const HOUR = 60 * MIN;

const DAY = 24 * HOUR;

/** The shortest window, and the window the Recorder opens with when none is kept. */
export const MIN_LEN = MIN;
export const OPEN_LEN = HOUR;
/** The session log's age limit when the Host does not say: `[sessions] log_days`' default. */
export const LOG_DAYS = 30;

/**
 * The window. `len`: its length, less the pad. `at`: the time at its end,
 * less the pad. `follow`: it ends at now, and `at` is now on each draw, so
 * the scale stays fixed while time passes.
 */
export interface Win {
  len: number;
  at: number;
  follow: boolean;
}

/** The room after the window's end, so the end labels of working bars fit: 6% of the length, at least 30 s. */
export const pad = (len: number) => Math.max(30 * SEC, 0.06 * len);

/** What the window covers now: start and end in ms. */
export function range(w: Win, now: number): { start: number; end: number } {
  const at = w.follow ? now : w.at;
  return { start: at - w.len, end: at + pad(w.len) };
}

/**
 * The reach: the start of the session log's retention. `days`: each Host's
 * `log_days` (absent: an older Host, so the default). `0` keeps all rows, so
 * the reach is the oldest row read, and at least the default.
 */
export function reachOf(days: (number | undefined)[], now: number, oldest: number): number {
  const ds = days.length ? days.map((d) => d ?? LOG_DAYS) : [LOG_DAYS];
  const back = now - LOG_DAYS * DAY;
  if (ds.includes(0)) return Math.min(oldest, back);
  return now - Math.max(...ds) * DAY;
}

/** The window's length within one minute and the whole reach. */
const clampLen = (len: number, now: number, reachStart: number) => Math.max(MIN_LEN, Math.min(Math.max(MIN_LEN, now - reachStart), len));

/** "The last N", following. */
export const lastN = (len: number, now: number, reachStart: number): Win => ({ len: clampLen(len, now, reachStart), at: now, follow: true });

/**
 * A window after a move: an end at now, past it, or within 10% of the
 * length from now follows. `back`: the person moved it back, so it stops
 * following, unless it cannot go back further. No start before the reach.
 */
export function settle(w: Win, now: number, reachStart: number, back = false): Win {
  const len = clampLen(w.len, now, reachStart);
  const at = Math.min(now, Math.max(w.at, reachStart + len));
  if (at >= now || (!back && at >= now - 0.1 * len)) return { len, at: now, follow: true };
  return { len, at, follow: false };
}

/** The window moved by `ms`: back when negative. A move back stops following; a move toward now follows again within 10%. */
export const pan = (w: Win, ms: number, now: number, reachStart: number): Win =>
  settle({ ...w, at: (w.follow ? now : w.at) + ms }, now, reachStart, ms < 0);

/** The window `f` times as long. A following window keeps following; another keeps its middle. */
export function zoom(w: Win, f: number, now: number, reachStart: number): Win {
  const len = clampLen(w.len * f, now, reachStart);
  if (w.follow) return { len, at: now, follow: true };
  return settle({ len, at: w.at + (len - w.len) / 2, follow: false }, now, reachStart);
}

/** A window from `start` to `end`, as a drag on the navigator picks it. An end at now follows. */
export const between = (start: number, end: number, now: number, reachStart: number): Win =>
  settle({ len: Math.max(MIN_LEN, end - start), at: Math.max(start, end), follow: false }, now, reachStart);

/** The live window: it ends at now and follows, with the same length. */
export const live = (w: Win, now: number, reachStart: number): Win => lastN(w.len, now, reachStart);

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

/** A duration as its parts: seconds under a minute, minutes under an hour, hours and minutes up to 48 h, else days and hours. */
export function durParts(ms: number): { d: number; h: number; m: number; s: number } {
  const secs = Math.max(0, Math.round(ms / SEC));
  if (secs < 60) return { d: 0, h: 0, m: 0, s: secs };
  const mins = Math.floor(secs / 60);
  if (mins > 48 * 60) return { d: Math.floor(mins / (24 * 60)), h: Math.floor((mins % (24 * 60)) / 60), m: 0, s: 0 };
  return { d: 0, h: Math.floor(mins / 60), m: mins % 60, s: 0 };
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
  /** A wait's or an exit's cause; `stalled` on `working`: the program printed nothing for 5 minutes. */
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
  /** With `truncated`: the reply holds all of `[covered_from, to]`. Absent from an older Host. */
  covered_from?: number;
  /** The Host's `[sessions] log_days`: `0` keeps all rows. Absent from an older Host. */
  log_days?: number;
  /** Asked with `tasks`: the ledger's rows of the work in the covered window, as `ledger_rows` gives them. Absent from an older Host, or when its ledger could not be read. */
  tasks?: Entry[];
  /** `tasks` holds only the newest work of the window. */
  tasks_truncated?: boolean;
  /** With `tasks`: the time of the oldest event the Host's event log keeps. Absent from an older Host: its rows have no `changes`. */
  changes_from?: number;
}

// ---- What the reads cover ----

/** One read of a Host's log: it holds every row of `[from, to]`, merged at `minMs`, and each session's state at `from`. */
export interface Piece {
  from: number;
  to: number;
  minMs: number;
  log: SessionLog;
}

/**
 * Where a reply's rows start. A reply that is not cut holds all of `[from,
 * to]`. A cut one says `covered_from`; an older Host does not, so the start
 * is a row that is surely in the window: each session's state at the start
 * takes one row at most, and the rows come oldest first.
 */
export function coveredFrom(log: SessionLog, from: number, to: number): number {
  if (!log.truncated) return from;
  if (log.covered_from != null) return Math.max(from, log.covered_from);
  const rows = log.transitions;
  if (!rows.length) return to;
  const n = new Set(rows.map((r) => r.session)).size;
  return Math.max(from, rows[Math.min(n, rows.length - 1)].at + 1);
}

/** A sorted list of ranges, less `[a, b]`. */
function cut(ranges: readonly [number, number][], a: number, b: number): [number, number][] {
  const out: [number, number][] = [];
  for (const [x, y] of ranges) {
    if (y < a || x > b) out.push([x, y]);
    else {
      if (x < a) out.push([x, a]);
      if (y > b) out.push([b, y]);
    }
  }
  return out;
}

/** The pieces after a new read: the older ones give up the range it holds. An empty read adds nothing. */
export function addPiece(pieces: readonly Piece[], p: Piece): Piece[] {
  const out: Piece[] = [];
  for (const q of pieces) for (const [from, to] of cut([[q.from, q.to]], p.from, p.to)) if (to > from) out.push({ ...q, from, to });
  if (p.to > p.from) out.push(p);
  return out.sort((a, b) => a.from - b.from);
}

/** The longest newest read that a read of the tasks' history replaces. A longer one stays, and the read starts at its end. */
export const HISTORY_SPAN = HOUR;

/**
 * The range to read for the tasks' history after a ledger change: from the
 * newest read's start to `now`. The reply holds each task open or ended in
 * it, with its changes. A newest read longer than `HISTORY_SPAN`, or coarser
 * than `minMs` asks for, is not read again: the range starts at its end.
 */
export function historyRead(pieces: readonly Piece[], now: number, minMs: number): [number, number] | null {
  if (!pieces.length) return null;
  const newest = pieces.reduce((a, b) => (b.to > a.to ? b : a));
  if (now <= newest.to) return null;
  const whole = newest.to - newest.from <= HISTORY_SPAN && newest.minMs <= 2 * minMs;
  return [whole ? newest.from : newest.to, now];
}

/** The most reads a Host's cache keeps. */
export const MAX_PIECES = 32;

/**
 * The pieces a cache keeps. Each piece that overlaps the window `w` stays,
 * however many, and so do `keep` (the read just made) and the newest read.
 * Past `max`, the others nearest the window stay; the rest go, and read
 * again when the window comes back to them.
 */
export function keepNear(pieces: readonly Piece[], w: { start: number; end: number }, keep: Piece | null = null, max = MAX_PIECES): Piece[] {
  if (pieces.length <= max) return [...pieces];
  const newest = pieces.reduce((a, b) => (b.to > a.to ? b : a));
  const far = (p: Piece) => (p.to < w.start ? w.start - p.to : p.from > w.end ? p.from - w.end : 0);
  // `keep` may have been trimmed into parts: each part of it is the same read.
  const pinned = pieces.filter((p) => p === newest || far(p) === 0 || (keep !== null && p.log === keep.log));
  const rest = pieces.filter((p) => !pinned.includes(p)).sort((a, b) => far(a) - far(b)).slice(0, Math.max(0, max - pinned.length));
  return [...pinned, ...rest].sort((a, b) => a.from - b.from);
}

/** How many ms of `[start, end]` no piece holds at `minMs` (`unread`): a read that does not lower it made no progress. */
export const unreadLen = (pieces: readonly Piece[], start: number, end: number, minMs = Infinity) =>
  unread(pieces, start, end, minMs).reduce((n, [a, b]) => n + (b - a), 0);

/**
 * The ranges of `[start, end]` that no piece holds, oldest first. `minMs`:
 * a piece merged at more than twice it counts as not read, so a finer
 * window reads it again.
 */
export function unread(pieces: readonly Piece[], start: number, end: number, minMs = Infinity): [number, number][] {
  let out: [number, number][] = end > start ? [[start, end]] : [];
  for (const p of pieces) if (p.minMs <= 2 * minMs) out = cut(out, p.from, p.to);
  return out.filter(([a, b]) => b > a);
}

/**
 * The pieces as one log. A session takes its newest piece's fields. A
 * piece gives its rows in its range, and each session's state at its start
 * unless another piece holds that time. A state that repeats the one
 * before it is no change, as in the log.
 */
export function joinPieces(pieces: readonly Piece[]): SessionLog | null {
  if (!pieces.length) return null;
  const sessions = new Map<string, LogSession>();
  const tasks = new Map<string, Entry>();
  let newest: Piece = pieces[0];
  for (const p of pieces) if (p.to >= newest.to) newest = p;
  // Older reads first, so a newer one's fields win.
  const byAge = [...pieces].sort((a, b) => a.to - b.to);
  for (const p of byAge) {
    for (const x of p.log.sessions) sessions.set(runKey(x.id, x.started_at), x);
    for (const x of p.log.tasks ?? []) tasks.set(x.uid, x);
  }
  const held = (at: number, self: Piece) => pieces.some((q) => q !== self && at >= q.from && at <= q.to);
  const rows: LogTransition[] = [];
  /** A piece's state at its start whose time another piece holds: it counts at the piece's start, where the other piece may not have it. */
  const seams: { at: number; r: LogTransition }[] = [];
  for (const p of pieces) {
    const before = new Map<string, LogTransition>();
    for (const r of p.log.transitions) {
      if (r.at < p.from) before.set(r.session, r);
      else if (r.at <= p.to) rows.push(r);
    }
    for (const r of before.values()) {
      if (held(r.at, p)) seams.push({ at: p.from, r });
      else rows.push(r);
    }
  }
  rows.sort((a, b) => a.at - b.at);
  // At a seam, the newer state counts from the piece's start when the rows before it say another.
  for (const { at, r } of seams) {
    // A real row of the session at the seam's time says its state there.
    if (rows.some((x) => x.at === at && x.session === r.session)) continue;
    let was: LogTransition | null = null;
    for (const x of rows) {
      if (x.at >= at) break;
      if (x.session === r.session) was = x;
    }
    if (!was || !sameRow(was, r)) rows.push({ ...r, at });
  }
  rows.sort((a, b) => a.at - b.at);
  const last = new Map<string, LogTransition>();
  const out: LogTransition[] = [];
  for (const r of rows) {
    const was = last.get(r.session);
    if (was && sameRow(was, r)) continue;
    last.set(r.session, r);
    out.push(r);
  }
  const anyTasks = pieces.some((p) => p.log.tasks);
  return {
    host_id: newest.log.host_id,
    sessions: [...sessions.values()].sort((a, b) => a.started_at - b.started_at),
    transitions: out,
    log_days: newest.log.log_days,
    ...(newest.log.changes_from != null ? { changes_from: newest.log.changes_from } : {}),
    ...(anyTasks ? { tasks: [...tasks.values()] } : {}),
    ...(pieces.some((p) => p.log.tasks_truncated) ? { tasks_truncated: true } : {}),
  };
}

/** The same state, cause and kind: no change, as in the log. */
const sameRow = (a: LogTransition, b: LogTransition) => a.state === b.state && (a.cause ?? null) === (b.cause ?? null) && (a.kind ?? null) === (b.kind ?? null);

// ---- States ----

/** A state a bar draws. `unread`: a range of the log not read yet, or cut from a reply. */
export type LaneState = "working" | "waiting" | "idle" | "shell" | "unread";
const STATES = new Set<string>(["working", "waiting", "idle", "shell"]);

/** A state from `at` on. `exit` ends the session. A wait carries its cause, and a reported one its kind and message. */
export interface Point {
  at: number;
  state: Exclude<LaneState, "unread"> | "exit";
  cause?: string | null;
  kind?: string | null;
  msg?: string | null;
}

/** Which state wins a merge: waiting over working over idle over shell. */
const RANK: Record<LaneState, number> = { shell: 0, idle: 1, working: 2, waiting: 3, unread: 4 };

/** The same state, cause and kind: a new message alone is no change, as in the log. */
const same = (a: Point, b: Point) => a.state === b.state && (a.cause ?? null) === (b.cause ?? null) && (a.kind ?? null) === (b.kind ?? null);

/** How far apart a state the view saw and the log's row of it may be: skiffd's hold and batch, and the two clocks. */
export const COMMIT_WINDOW = 5 * SEC;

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
  if (s.state === "working") return { at, state: "working", cause: s.program_status?.stalled ? "stalled" : null };
  return { at, state: "idle" };
}

/**
 * The agent this session ran exited and the shell (or another program) is
 * in front, as skiffd's log says it (`session_log/rows.rs`): the launch
 * wrapper handed it over, or the agent seen in front is gone from there. A
 * restored session that still offers to resume its agent is a plain shell:
 * its agent ran before the restore, so the log has it idle.
 */
export function shellNow(s: SessionInfo): boolean {
  if (s.state === "done" || s.resume) return false;
  return s.agent_exit != null || (!!s.was && s.foreground_program !== s.was.agent);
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
  /** The session's `started_at`: a ledger `pane_gen` names it. */
  gen: number;
  /** Where its bar starts: `gen`, or with no log, when the view opened. */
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
  /** The log for the window. `null`: the Host has none, or none is read yet. */
  log: SessionLog | null;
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
      run: { key: runKey(s.id, s.started_at), id: s.id, gen: s.started_at, start: s.started_at, end: s.ended_at ?? null, lost: false, points: [] },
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
      info.run.points.push({ at: tr.at, state: tr.state as Point["state"], cause: tr.cause ?? null, kind: tr.kind ?? null, msg: tr.msg ?? null });
    }
  }
  const gone = new Set((inp.gone ?? []).map((s) => runKey(s.id, s.started_at)));
  for (const s of [...inp.live, ...(inp.gone ?? [])]) {
    const key = runKey(s.id, s.started_at);
    let info = infos.get(key);
    if (!info) {
      // With no log, the view knows a session's states from the time it opened.
      const start = inp.log ? s.started_at : Math.max(s.started_at, inp.opened);
      info = { run: { key, id: s.id, gen: s.started_at, start, end: null, lost: false, points: [] }, actor: null, agent: null, name: null, cwd: s.cwd, project: null, live: null };
      add(info);
    }
    if (!gone.has(key)) info.live = s;
    if (s.coordinator) info.actor = "admiral";
    else if (s.skipper) info.actor ??= `skipper:${s.skipper}`;
  }
  // The states the open view saw. A state seen at t is the log's own when
  // the log holds the same state within COMMIT_WINDOW of t: a row of it
  // starts in [t - w, t + w], or its span runs into that range. A span ends
  // at the next row; the log's last row is a span of its own instant, so
  // past the log's end what the view saw stands. A log's own state adds
  // nothing, so a late look at a wait the log already ended adds no second
  // wait; an older span of the state confirms nothing. The latest state the
  // view saw is the session's now: it always stands when it differs from the
  // log's last state. Any other stays, with the one after it, which ends it.
  // A read's end time is no proof that a change is in it: skiffd holds and
  // batches its writes.
  for (const info of infos.values()) {
    const log = info.run.points;
    const extra: Point[] = [];
    let kept = false;
    const obs = inp.seen.get(info.run.key) ?? [];
    const lastLog = log[log.length - 1];
    for (const [n, p] of obs.entries()) {
      if (p.state === "exit") {
        info.run.end ??= p.at;
        break;
      }
      const [lo, hi] = [p.at - COMMIT_WINDOW, p.at + COMMIT_WINDOW];
      let known = false;
      const now = n === obs.length - 1 && !(lastLog && same(lastLog, p));
      if (inp.log && !now) {
        for (let i = Math.max(0, after(log, lo) - 1); i < log.length && log[i].at <= hi; i++) {
          const end = log[i + 1]?.at ?? log[i].at;
          if (end >= lo && same(log[i], p)) {
            known = true;
            break;
          }
        }
      }
      if (!known || kept) extra.push(p);
      kept = !known;
    }
    if (!extra.length) continue;
    const all = [...log, ...extra].sort((a, b) => a.at - b.at);
    info.run.points = all.filter((p, i) => i === 0 || !same(all[i - 1], p));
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

// ---- Quiet lanes ----

/** The marks a lane's activity reads: where a bracket draws, its send tick's lane, and its span. */
export type MarkSpan = Pick<TaskMark, "lane" | "from" | "start" | "end">;

const BUSY: ReadonlySet<string> = new Set(["working", "waiting"]);

/** The lane runs or waits now. */
export const busyNow = (l: Lane) => !!l.live && BUSY.has(l.live.state);

/**
 * The lane has activity in `[start, end]`: a working or waiting span of one
 * of its sessions, a bracket on it, or a send tick from it. A lane that is
 * working or waiting now has activity in every window.
 */
export function activeIn(l: Lane, marks: readonly MarkSpan[], start: number, end: number, now: number): boolean {
  if (busyNow(l)) return true;
  for (const r of l.runs) {
    const stop = runEnd(r, now);
    if (r.start > end || stop < start) continue;
    const pts = r.points;
    for (let i = Math.max(0, after(pts, start) - 1); i < pts.length; i++) {
      const a = Math.max(pts[i].at, r.start);
      if (a > end || a > stop) break;
      const b = Math.min(pts[i + 1]?.at ?? stop, stop);
      if (BUSY.has(pts[i].state) && b >= start) return true;
    }
  }
  return marks.some((m) => (m.lane === l.key ? m.start <= end && (m.end ?? now) >= start : m.from === l.key && m.start >= start && m.start <= end));
}

/**
 * The lanes of `set` with no activity in `[start, end]`: each worker with
 * none, and each head with none whose workers in the set are all quiet. A
 * head with a worker that shows stays, so the worker keeps its place.
 */
export function quietLanes(lanes: readonly Lane[], set: ReadonlySet<string>, marks: readonly MarkSpan[], start: number, end: number, now: number): Set<string> {
  const near = new Map<string, MarkSpan[]>();
  const put = (k: string | null, m: MarkSpan) => {
    if (k) near.set(k, [...(near.get(k) ?? []), m]);
  };
  for (const m of marks) {
    put(m.lane, m);
    if (m.from !== m.lane) put(m.from, m);
  }
  const out = new Set<string>();
  const kept = new Set<string>();
  for (const l of lanes) {
    if (!set.has(l.key) || l.kind !== "worker") continue;
    if (activeIn(l, near.get(l.key) ?? [], start, end, now)) kept.add(l.group);
    else out.add(l.key);
  }
  for (const l of lanes) {
    if (!set.has(l.key) || l.kind === "worker" || kept.has(l.key)) continue;
    if (!activeIn(l, near.get(l.key) ?? [], start, end, now)) out.add(l.key);
  }
  return out;
}

// ---- Thin lanes ----

/** A worker lane's height, and a thin one's, in px at zoom 1. A thin lane holds one line of its name at 13 px. */
export const LANE_H = 28;
export const THIN_H = 20;
/** The workers go back to 28 px only with this many lanes to spare. */
const SPARE = 4;

/**
 * All workers go thin when more of them show than fit in the scroll view at
 * 28 px (`room`), and back only when they fit with four lanes to spare, so it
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
 * stronger neighbor; a wait is never merged away and keeps 2 px. `gaps`: the
 * ranges of the log not read, oldest first, which draw as `unread` until a
 * read holds them. `null`: the session is not in the window.
 */
export function barOf(r: Run, start: number, end: number, now: number, tw: number, least: number, margin = 0, gaps: readonly [number, number][] = []): Bar | null {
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
  const put = (p: Point | null, state: LaneState, a: number, b: number) =>
    raw.push({ x0: clip(x(a)), x1: clip(x(b)), state, from: a, to: b, cause: p?.cause ?? null, kind: p?.kind ?? null, msg: p?.msg ?? null });
  const push = (p: Point | null, a: number, b: number) => {
    if (b < from || a > to) return;
    const state: LaneState = p && p.state !== "exit" ? p.state : "idle";
    let at = a;
    for (const [g0, g1] of gaps) {
      if (g1 <= at || g0 >= b) continue;
      if (g0 > at) put(p, state, at, g0);
      put(null, "unread", Math.max(at, g0), Math.min(b, g1));
      at = Math.min(b, g1);
    }
    if (at < b || at === a) put(p, state, at, b);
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
    if (prev && prev.state === s.state && prev.cause === s.cause && prev.state !== "waiting" && prev.x1 >= s.x0 - 0.01) {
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
  /** Each change of its state that the Host's event log keeps, oldest first. Absent or empty: one plain bracket. */
  changes?: readonly TaskChange[];
  /** The time from which the Host's event log keeps changes. Absent: one plain bracket. */
  changesFrom?: number | null;
}

/** One change of a ledger row's state, as the Host's event log has it. */
export interface TaskChange {
  at: number;
  state: string;
}

/** The states a stretch draws. */
export type StretchState = "pending" | "sent" | "blocked" | "done";

/** A part of a bracket in one state. `to` `null`: it ends at now. */
export interface Stretch {
  from: number;
  to: number | null;
  state: StretchState;
}

const STRETCH: ReadonlySet<string> = new Set(["pending", "sent", "blocked", "done"]);

/**
 * A bracket's stretches: one for each state its task had from `start` to
 * `end`, from its changes. None, so one plain bracket: with no changes, with
 * a send before `changesFrom` (the log does not hold its start), or with a
 * state this app does not know.
 */
export function stretchesOf(tk: Pick<TaskIn, "sent" | "changes" | "changesFrom">, start: number, end: number | null): Stretch[] {
  const list = tk.changes ?? [];
  if (!list.length || tk.changesFrom == null || tk.sent < tk.changesFrom) return [];
  if (list.some((c) => !STRETCH.has(c.state))) return [];
  const out: Stretch[] = [];
  list.forEach((c, i) => {
    const next = list[i + 1]?.at ?? end;
    const from = Math.max(start, i === 0 ? start : c.at);
    const to = next === null ? null : Math.max(from, end === null ? next : Math.min(next, end));
    // A state that ended before the bracket starts draws nothing. The last one stays: it is the state at the end.
    if (to !== null && to <= start && i < list.length - 1) return;
    out.push({ from: end === null ? from : Math.min(from, end), to, state: c.state as StretchState });
  });
  return out;
}

/**
 * The run a task joins: the session with its `pane_gen` as its start. With no
 * `pane_gen` (an older ledger), the newest run that started at or before the
 * send, else the first run, which started for it. `runs`: one id's runs.
 */
export function joinRun(runs: readonly Run[], gen: number | null, sent: number): Run | null {
  if (!runs.length) return null;
  if (gen !== null) return runs.find((r) => r.gen === gen) ?? null;
  let out: Run | null = null;
  for (const r of runs) if (r.gen <= sent && (!out || r.gen > out.gen)) out = r;
  return out ?? runs.reduce((a, b) => (b.gen < a.gen ? b : a));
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
  /** Its bracket line under the bar: the first of 0, 1 and 2 free at its start. */
  level: number;
  plan: string | null;
  /** The first task of its plan: the plan's title leads its words. */
  planFirst: boolean;
  /** Its states in turn. Empty: one plain bracket. */
  stretches: Stretch[];
}

/** The bracket lines under a bar. */
export const LINES = 3;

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
 * overlap on one lane stack on up to three lines.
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
    const base = { key: markKey(host, tk.uid), uid: tk.uid, kind: tk.kind, end: tk.end, pending: tk.pending, elsewhere: tk.elsewhere, level: 0, plan: tk.plan, planFirst: false, stretches: [] as Stretch[] };
    if (tk.kind === "handoff") {
      const on = lane(tk.project);
      if (on) out.push({ ...base, lane: on, from: lane(tk.owner), start: tk.sent, stretches: stretchesOf(tk, tk.sent, tk.end) });
      continue;
    }
    const list = tk.pane_id && !tk.elsewhere ? runsOf.get(tk.pane_id) ?? [] : [];
    const run = joinRun(list.map((x) => x.run), tk.pane_gen, tk.sent);
    const at = run ? list.find((x) => x.run === run)! : null;
    if (at) {
      const from = lane(tk.owner);
      const start = Math.max(tk.sent, run!.start);
      out.push({ ...base, lane: at.lane, from: from === at.lane ? null : from, start, stretches: stretchesOf(tk, start, tk.end) });
    } else if (tk.elsewhere || (tk.pending && !tk.pane_id)) {
      const on = lane(tk.owner);
      if (on) out.push({ ...base, lane: on, from: null, start: tk.sent, stretches: stretchesOf(tk, tk.sent, tk.end) });
    }
  }
  // The stack: in send order, each bracket takes the first line free at its start. With all three taken, the one that frees first.
  const byLane = new Map<string, TaskMark[]>();
  for (const m of out) byLane.set(m.lane, [...(byLane.get(m.lane) ?? []), m]);
  for (const list of byLane.values()) {
    list.sort((a, b) => a.start - b.start || (a.uid < b.uid ? -1 : 1));
    const ends = Array<number>(LINES).fill(-Infinity);
    for (const m of list) {
      let line = ends.findIndex((e) => m.start >= e);
      if (line < 0) line = ends.indexOf(Math.min(...ends));
      m.level = line;
      ends[line] = m.end ?? Infinity;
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

/**
 * A word of a label, with its width in px. Tier 0 is the title: a label
 * draws only with it. Tier 1 (the need word, the outcome, "pane gone",
 * "elsewhere", the result chip) drops after tier 2 (the plan's title,
 * "sent ×N", "Result flushed", "reported", "N of M reported", the commit
 * chip), which drops first.
 */
export interface LabelPart {
  id: string;
  text: string;
  tier: 0 | 1 | 2;
  w: number;
}

/** A label that wants to draw at `x` (a span's end). `prio`: the lit one first, then waits, then tasks; `order`: newer first among equals. */
export interface LabelCand {
  key: string;
  x: number;
  prio: number;
  order: number;
  /** The title first, then the other words in the order they show. */
  parts: LabelPart[];
  /** A finished task's icon, in px wide: it draws alone where the title does not fit. */
  icon?: number;
}

/** A label as it draws: its room, the words that fit, and whether the title is cut with an ellipsis. */
export interface LabelPlan {
  key: string;
  x: number;
  room: number;
  parts: LabelPart[];
  cut: boolean;
  /** The icon alone, with no words. */
  icon?: boolean;
}

/** The label's sizes in px: its side padding in all, the gap between words, the least room for a cut title, the space between labels. */
export interface LabelSizes {
  pad: number;
  gap: number;
  cutMin: number;
  space: number;
}

/** A span of a lane that no label's words may cover, in px from the window's start. A bar has its state. */
export type Span = Pick<Seg, "x0" | "x1"> & Partial<Pick<Seg, "state">>;

/** The spans that a lane's bars and brackets take. Idle is the thin line a label sits on, and a range not read yet holds no state: both are clear. */
export const takenSpans = (segs: readonly Seg[], brackets: readonly Span[]): Span[] => [...segs.filter((s) => s.state !== "idle" && s.state !== "unread"), ...brackets];

/**
 * Where a finished task's icon, `w` px wide, goes: from the task's end at
 * `x`, over the bar that goes on there. It covers no wait: before a wait that
 * starts in its slot it moves back to end at the wait's start. `null`: there
 * is no such place, as for a task that ended in a wait.
 */
function iconSlot(x: number, w: number, spans: readonly Span[]): number | null {
  const waits = (at: number) => spans.filter((s) => s.state === "waiting" && s.x1 > at + 0.01 && s.x0 < at + w - 0.01);
  const hit = waits(x);
  if (!hit.length) return x;
  const first = Math.min(...hit.map((s) => s.x0));
  return first < x - 0.01 || waits(first - w).length ? null : first - w;
}

/**
 * The labels of one lane. All or nothing: a label draws only where its title
 * fits whole, or, for a long title, with at least `cutMin` px of it before
 * the ellipsis. One label for each span of room: the labels claim their room
 * the lit one first, then waits and "stalled", then tasks newest first, and
 * a label that would touch one already placed does not draw. Its bracket
 * stays. Each placed label then takes the room up to the next one, and the
 * other words fill it, tier 1 before tier 2, each whole or not at all. A
 * label's room ends where the next of the `spans` (`takenSpans`) starts. A
 * finished task whose title does not draw tries its icon (`iconSlot`), in
 * the same order and with the same space to the others.
 */
export function planLabels(cands: readonly LabelCand[], tw: number, sz: LabelSizes, spans: readonly Span[] = []): LabelPlan[] {
  // Where the clear room after a mark ends. A span that ends at the mark is before it.
  const clear = (x: number) => spans.reduce((to, s) => (s.x1 > x + 0.01 ? Math.min(to, Math.max(x, s.x0)) : to), tw);
  const need = (c: LabelCand) => sz.pad + (c.parts[0].w <= sz.cutMin ? c.parts[0].w : sz.cutMin);
  const order = [...cands].filter((c) => c.parts.length && c.parts[0].tier === 0).sort((a, b) => b.prio - a.prio || b.order - a.order || b.x - a.x);
  const taken: { c: LabelCand; x0: number; x1: number; to: number; icon: boolean }[] = [];
  const free = (x0: number, x1: number) => x0 >= 0 && x1 <= tw && !taken.some((t) => x0 < t.x1 + sz.space && t.x0 < x1 + sz.space);
  for (const c of order) {
    const to = clear(c.x);
    const x1 = c.x + need(c);
    if (x1 <= to && free(c.x, x1)) {
      taken.push({ c, x0: c.x, x1, to, icon: false });
      continue;
    }
    const at = c.icon ? iconSlot(c.x, c.icon, spans) : null;
    if (at !== null && free(at, at + c.icon!)) taken.push({ c, x0: at, x1: at + c.icon!, to: at + c.icon!, icon: true });
  }
  taken.sort((a, b) => a.x0 - b.x0);
  return taken.map(({ c, x0, to, icon }, i) => {
    if (icon) return { key: c.key, x: x0, room: to - x0, parts: [], cut: false, icon };
    const next = taken[i + 1];
    const room = Math.min(next ? next.x0 - sz.space : to, to) - c.x;
    const avail = room - sz.pad;
    const title = c.parts[0];
    if (title.w > avail) return { key: c.key, x: c.x, room, parts: [title], cut: true };
    let used = title.w;
    const keep = new Set<LabelPart>([title]);
    for (const tier of [1, 2] as const) {
      for (const p of c.parts) {
        if (p.tier !== tier) continue;
        if (used + sz.gap + p.w > avail) continue;
        used += sz.gap + p.w;
        keep.add(p);
      }
    }
    return { key: c.key, x: c.x, room, parts: c.parts.filter((p) => keep.has(p)), cut: false };
  });
}

/** A send tick on screen: at `x`, from lane line `from`, between `y0` and `y1`. */
export interface Tick {
  x: number;
  from: string;
  y0: number;
  y1: number;
  pending: boolean;
}

/**
 * Send ticks closer than `gap` px merge: ticks from one sender lane that fall
 * within `gap` of the one before them draw as one tick at the newest send,
 * from the highest to the lowest of their ends, with their count. A merged
 * tick is pending only when all its sends are.
 */
export function mergeTicks(ticks: readonly Tick[], gap: number): (Tick & { count: number })[] {
  const out: (Tick & { count: number })[] = [];
  const byFrom = new Map<string, Tick[]>();
  for (const t of ticks) byFrom.set(t.from, [...(byFrom.get(t.from) ?? []), t]);
  for (const list of byFrom.values()) {
    list.sort((a, b) => a.x - b.x);
    let cur: (Tick & { count: number }) | null = null;
    for (const t of list) {
      if (cur && t.x - cur.x < gap) {
        cur.x = t.x;
        cur.y0 = Math.min(cur.y0, t.y0);
        cur.y1 = Math.max(cur.y1, t.y1);
        cur.pending = cur.pending && t.pending;
        cur.count++;
      } else {
        cur = { ...t, count: 1 };
        out.push(cur);
      }
    }
  }
  return out.sort((a, b) => a.x - b.x);
}

/**
 * What an axis tick says: the date at a day step and at each local midnight,
 * the date and the time on the first tick of an hour step, else the time.
 * `offset`: the zone's offset in ms east of UTC.
 */
export function axisKind(at: number, step: number, first: boolean, offset = 0): "date" | "datetime" | "time" {
  if (step >= DAY || (at + offset) % DAY === 0) return "date";
  return first ? "datetime" : "time";
}

/** The window crosses a local midnight, so its readout takes dates. */
export const crossesDay = (a: number, b: number, offset = 0) => Math.floor((a + offset) / DAY) !== Math.floor((b + offset) / DAY);

// ---- The navigator ----

/**
 * The navigator's scale: times in `[s, e]` across a strip `w` px wide, with
 * `padL` and `padR` px of room at the ends so both edge handles stay on the
 * strip at the reach's start and at now.
 */
export function navScale(s: number, e: number, w: number, padL: number, padR: number) {
  const span = Math.max(1, e - s);
  const inner = Math.max(1, w - padL - padR);
  return {
    x: (ms: number) => padL + ((ms - s) / span) * inner,
    ms: (x: number) => s + ((x - padL) / inner) * span,
  };
}

/** The lengths of a column's slice, shortest first. */
const SLICES = [MIN, 2 * MIN, 5 * MIN, 10 * MIN, 15 * MIN, 20 * MIN, 30 * MIN, HOUR, 2 * HOUR, 3 * HOUR, 4 * HOUR, 6 * HOUR, 12 * HOUR, DAY];

/** The slice for a strip that shows `span` on `inner` px: the shortest one whose column is `least` px wide or more. */
export const sliceOf = (span: number, inner: number, least: number): number => SLICES.find((v) => (v / Math.max(1, span)) * inner >= least) ?? SLICES[SLICES.length - 1];

/** The strip's columns: for each slice, how many lanes worked, waited or failed in it. */
export interface Columns {
  work: number[];
  wait: number[];
  fail: number[];
}

/**
 * The columns of `n` slices, each `step` long, from `from` on. A lane counts
 * once in a slice, by its most urgent state there: a task of it that failed
 * (`fails`), else a wait, else work. Idle and shell do not count. `gaps`: the
 * ranges of a Host block's log that are not read, oldest first; a lane counts
 * nothing in them, as its state there is not known.
 */
export function columnsOf(lanes: readonly Lane[], fails: readonly { lane: string; at: number }[], from: number, step: number, n: number, now: number, gaps: ReadonlyMap<string, readonly [number, number][]> = new Map()): Columns {
  const out: Columns = { work: Array(n).fill(0), wait: Array(n).fill(0), fail: Array(n).fill(0) };
  const to = from + n * step;
  const each = (a: number, b: number, fn: (i: number) => void) => {
    // A span that ends at a slice's start is not in that slice.
    const last = Math.min(n - 1, Math.max(Math.floor((a - from) / step), Math.ceil((b - from) / step) - 1));
    for (let i = Math.max(0, Math.floor((a - from) / step)); i <= last; i++) fn(i);
  };
  const failed = new Map<string, number[]>();
  for (const f of fails) if (f.at >= from && f.at < to) failed.set(f.lane, [...(failed.get(f.lane) ?? []), f.at]);
  const level = new Uint8Array(n);
  for (const l of lanes) {
    level.fill(0);
    const holes = gaps.get(l.host) ?? [];
    for (const r of l.runs) {
      const stop = runEnd(r, now);
      if (r.start >= to || stop < from) continue;
      const pts = r.points;
      for (let i = Math.max(0, after(pts, from) - 1); i < pts.length; i++) {
        let a = Math.max(pts[i].at, r.start, from);
        if (a >= to || a > stop) break;
        if (!BUSY.has(pts[i].state)) continue;
        const b = Math.min(pts[i + 1]?.at ?? stop, stop, to);
        const v = pts[i].state === "waiting" ? 2 : 1;
        const put = (x: number, y: number) => each(x, y, (j) => (level[j] = Math.max(level[j], v)));
        for (const [g0, g1] of holes) {
          if (g1 <= a || g0 >= b) continue;
          if (g0 > a) put(a, g0);
          a = g1;
        }
        if (a < b) put(a, b);
      }
    }
    for (const at of failed.get(l.key) ?? []) level[Math.floor((at - from) / step)] = 3;
    for (let i = 0; i < n; i++) if (level[i]) (level[i] === 3 ? out.fail : level[i] === 2 ? out.wait : out.work)[i]++;
  }
  return out;
}

// ---- The navigator's strip and direct moves ----

/** The spans the range control offers, shortest first. `Infinity`: the whole reach. */
export const NAV_SPANS = [6 * HOUR, DAY, 7 * DAY, Infinity];

/**
 * The span the strip opens with when none is kept: the shortest in which a
 * window `len` long fills less than half the strip, else the whole reach.
 */
export const navPick = (len: number): number => NAV_SPANS.find((s) => len < s / 2) ?? Infinity;

/** The span for a range `total` long (window and pad): `span` when it holds it, else the next that does. Only a move from outside the strip asks. */
export const navGrow = (span: number, total: number): number => NAV_SPANS.find((s) => s >= span && s + 1 >= total) ?? Infinity;

/**
 * Where the navigator's strip lies: `span` long (the range control's), at
 * most the reach (`reach.s` to `reach.e`, now plus the window's pad).
 * `tail`: the strip ends at the reach's end and goes with now. Else it keeps
 * its place from `prev` (its middle, when the span is new). Then it moves
 * only as far as it must to hold the window, so a window moved from the
 * lanes or the keys takes the strip with it. The span does not change here.
 */
export function navContext(prev: { s: number; e: number } | null, r: { start: number; end: number }, tail: boolean, reach: { s: number; e: number }, span: number): { s: number; e: number } {
  const lo = Math.min(reach.s, r.start);
  const hi = Math.max(reach.e, r.end);
  const len = Math.max(1, Math.min(span, hi - lo));
  let s: number;
  if (tail) s = hi - len;
  else if (!prev) s = (r.start + r.end) / 2 - len / 2;
  else s = Math.abs(prev.e - prev.s - len) < 1 ? prev.s : (prev.s + prev.e) / 2 - len / 2;
  if (r.start < s || r.end - r.start > len + 1) s = r.start;
  else if (r.end > s + len) s = r.end - len;
  s = Math.max(lo, Math.min(s, hi - len));
  return { s, e: s + len };
}

/** The strip one step earlier (`dir` -1) or later (1): half its span, inside the reach. */
export function navShift(c: { s: number; e: number }, dir: -1 | 1, reach: { s: number; e: number }): { s: number; e: number } {
  const len = c.e - c.s;
  const s = Math.max(reach.s, Math.min(c.s + (dir * len) / 2, reach.e - len));
  return { s, e: s + len };
}

/** The window that covers `start` to `end`, its pad included: the inverse of `range`. */
export function winOf(start: number, end: number): { len: number; at: number } {
  let at = (end + 0.06 * start) / 1.06;
  if (0.06 * (at - start) < 30 * SEC) at = end - 30 * SEC;
  const len = Math.max(MIN_LEN, at - start);
  return { len, at: start + len };
}

/**
 * The window inside the strip `c`, after the strip took a new span or
 * place: it keeps its length and moves as little as it must; a window
 * longer than the strip takes the strip's length and keeps its end. A
 * window at the end of a strip that ends at now (`tail`) follows.
 */
export function navKeep(w: Win, c: { s: number; e: number }, tail: boolean, now: number): Win {
  const r = range(w, now);
  let { start, end } = r;
  const cut = end - start > c.e - c.s + 1;
  if (cut) start = end - (c.e - c.s);
  const d = start < c.s ? c.s - start : end > c.e ? c.e - end : 0;
  if (d === 0 && !cut) return w;
  return place(start + d, end + d, c, tail, now, cut ? undefined : w.len);
}

/** The window over `start` to `end` on the strip `c`. An end at the end of a strip that ends at now follows. `keep`: the length of a window that only moved. */
function place(start: number, end: number, c: { s: number; e: number }, tail: boolean, now: number, keep?: number): Win {
  const { len, at } = winOf(start, end);
  if (at >= now || (tail && end >= c.e - 1)) return { len: keep ?? Math.max(MIN_LEN, now - start), at: now, follow: true };
  return { len, at, follow: false };
}

/**
 * A drag on the strip, `dms` from where it began on the window `w0`: the
 * box (`"box"`) or one edge (`"l"`, `"r"`). The window stays inside the
 * strip `c`, and the strip does not move. The edge that is not held keeps
 * its place. No snap: the window follows only at the end of a strip that
 * ends at now (`tail`).
 */
export function navDrag(w0: Win, part: "box" | "l" | "r", dms: number, c: { s: number; e: number }, tail: boolean, now: number): Win {
  const r = range(w0, now);
  // The shortest range a window covers: its least length and that pad.
  const least = MIN_LEN + pad(MIN_LEN);
  let { start, end } = r;
  if (part === "l") start = Math.max(c.s, Math.min(start + dms, end - least));
  else if (part === "r") end = Math.min(c.e, Math.max(end + dms, start + least));
  else {
    const d = Math.max(c.s - start, Math.min(dms, c.e - end));
    start += d;
    end += d;
  }
  if (start === r.start && end === r.end) return w0;
  return place(start, end, c, tail, now, part === "box" ? w0.len : undefined);
}

/**
 * The window `f` times as long around the time `anchor` (the pointer's): the
 * anchor keeps its place on the timeline. A window that ends near now after
 * it follows again, as `settle` says.
 */
export function zoomAt(w: Win, f: number, anchor: number, now: number, reachStart: number): Win {
  const r = range(w, now);
  const p = Math.min(1, Math.max(0, (anchor - r.start) / Math.max(1, r.end - r.start)));
  const len = Math.max(MIN_LEN, Math.min(Math.max(MIN_LEN, now - reachStart), w.len * f));
  const total = len + pad(len);
  const start = anchor - p * total;
  return settle({ len, at: start + len, follow: false }, now, reachStart, start + len < (w.follow ? now : w.at));
}

/**
 * The window moved by `dx` px on a timeline `tw` px wide: a drag of the
 * lanes to the right goes back in time, as the content follows the pointer.
 * `content`: true for a lane drag, false for a move of the navigator's box
 * or a sideways wheel, which goes the way of `dx`.
 */
export function panPx(w: Win, dx: number, tw: number, now: number, reachStart: number, content: boolean): Win {
  const r = range(w, now);
  const ms = (dx / Math.max(1, tw)) * (r.end - r.start);
  return pan(w, content ? -ms : ms, now, reachStart);
}

/** A press on the lanes becomes a sideways drag past 4 px, when it goes more sideways than up or down. Less is a click. */
export const laneDrag = (dx: number, dy: number, least = 4) => Math.abs(dx) >= least && Math.abs(dx) >= Math.abs(dy);
