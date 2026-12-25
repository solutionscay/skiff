/**
 * The Recorder (#306): Mission control's second view. One lane for each
 * session on a time axis, with the session's states over time: Admiral, each
 * Skipper scope (a restarted Skipper keeps its lane) and each worker agent
 * session, one block per Host, in the tree's order. The states come from
 * the Host's session state log (`session_log@1`) and from the live sessions,
 * so past waits show at their true length. A Host without the log shows its
 * live sessions from the time the view opened. recorderModel.ts does the sums.
 *
 * One view. The name column stays in place; the timeline shows the window.
 * The navigator is one row over the axis: a strip of the reach, the session
 * log's retention. The range control sets the strip's span (6 h, 1 d, 7 d or
 * all) and its arrows move it earlier or later. The strip's columns count the
 * lanes that worked, waited or failed in each slice of time. The window is a box inside the
 * strip: drag the box to move it, drag an edge to widen or narrow it. A
 * window that ends at now follows at a fixed scale. The window's length and
 * the strip's span are kept for the next open.
 *
 * The set of lanes changes only when the person moves the window, when a
 * session starts (its lane appends at the end of its group) and in the
 * once-a-minute sweep while the window follows. Lanes keep their node by
 * key, and draw only in the scroll view and its buffer.
 * Nothing folds. A window change is instant.
 *
 * Tasks come from the Ledger's rows and model (`taskLook`, `taskTargets`). A
 * task is one block on its worker's lane, from its send to its end, with its
 * name in it and a send line from its owner's lane. Its ground says how it
 * stands: gray finished, blue open, amber waits for the person, red failed.
 * The line at its foot shows when the agent worked; each wait is an amber
 * part. Work outside a task is a low mark on the lane's foot line, and so
 * are a Skipper's turns. A hand-off is a quiet block on its target Skipper's
 * lane. Tasks of one lane that overlap take a row each (`stackTasks`). A
 * click on a block opens its result. Enter and Shift+Enter on a lit block do
 * what the Ledger row's click and icon do.
 */
import { step as traceStep } from "../../diagnostics/stalls";
import { pageRoute } from "../../platform/invoke";
import type { SessionInfo } from "../../platform/types";
import { agentIcon, agentKind, agentProgram, programIcon } from "../../appearance/agentIcon";
import { skiffAgentName, skipperWord } from "../../app/skiffAgent";
import { S, sessions } from "../../app/state";
import { h, setAttr, setText } from "../../ui/dom";
import { move, still } from "../../ui/motion";
import { t, tn } from "../../i18n";
import { axisTime, clockTime, dateTime, shortDate, zoneOffset } from "../../i18n/time";
import { generation as ledgerGen, ledgerRows, titleOf, type Entry } from "../ledgerStore";
import { needWord, taskLook, taskTargets, type Look, type Target } from "../ledgerModel";
import { openLedgerResult } from "../../terminal/peek";
import { fuzzy, locate, scopeName, taskTitle } from "../model";
import { faceSig, skipperFace } from "../skipperFace";
import { skipperStateWord } from "../skippersView";
import { treeSections } from "../tree";
import { closeMission } from "../missionMotion";
import type { BoardCommand } from "../missionLayout";
import * as M from "./recorderModel";

/** One Host the Recorder draws: a block of lanes, framed when there is more than one. */
export interface RecHost {
  /** Its connection entry, as a string. */
  key: string;
  up: boolean;
  /** Changes when the Host connects again, so its log is read again. */
  gen: number;
  /** Runs `fn` with this Host's sessions, rows and settings. */
  within<T>(fn: () => T): T;
  /** Its frame head: icon, name, and counts or the connection state. */
  head(): Node[];
  /** Puts this Host on the page, so a pane of it can open. */
  focus(): void;
  /** Reads its session log for `[from, to]`, with the ledger's work in it where the Host has the ledger. `null`: the Host has no log. */
  log(from: number, to: number, minMs: number): Promise<M.SessionLog> | null;
}

/** A Host's log as read: the ranges each read holds, and the reads as one log. */
interface LogCache {
  gen: number;
  pieces: M.Piece[];
  /** The pieces as one log; `null`: none read yet, or the Host has none. */
  log: M.SessionLog | null;
  /** The Host has no log: its lanes show the live sessions from the time the view opened. */
  none: boolean;
  /** Changes with each read, so the lanes build again. */
  version: number;
  pending: boolean;
  /** A read that failed or added nothing waits this long before the next, twice as long each time. 0: no wait. */
  backoff: number;
  /** No read before this time. */
  retryAt: number;
  /** The draw that comes at `retryAt`, so a still window reads again on its own. */
  timer: ReturnType<typeof setTimeout> | null;
  /** The ledger's generation that the task history was asked for. `-1`: none yet. */
  ledger: number;
  /** A ledger change waits until this time, then one read brings the tasks' history. 0: none waits. */
  freshAt: number;
  /** The draw that comes at `freshAt`. */
  fresh: ReturnType<typeof setTimeout> | null;
}

/** The Host's event log holds a ledger change within 2 s. The read of the tasks' history waits this long after one. */
const HISTORY_WAIT = 3_000;

/** The first wait after a read that failed or added nothing, and the longest. */
const FIRST_BACKOFF = 30_000;
const MAX_BACKOFF = 10 * 60_000;

const MINUTE = 60_000;
const DAY = 24 * 3600_000;
/** Where the window's length is kept between opens. */
const LEN_KEY = "skiff.recorder.len";
/** The kept length, else about the last hour. */
function keptLen(): number {
  const v = Number(localStorage.getItem(LEN_KEY));
  return Number.isFinite(v) && v >= M.MIN_LEN ? v : M.OPEN_LEN;
}
const keepLen = (len: number) => localStorage.setItem(LEN_KEY, String(Math.round(len)));
/** Where the strip's span is kept between opens: ms, or "all" for the reach. */
const SPAN_KEY = "skiff.recorder.span";
/** The kept span, when it is one the range control offers. */
function keptSpan(): number | null {
  const raw = localStorage.getItem(SPAN_KEY);
  const v = raw === "all" ? Infinity : Number(raw);
  return raw !== null && M.NAV_SPANS.includes(v) ? v : null;
}
const keepSpan = (span: number) => localStorage.setItem(SPAN_KEY, Number.isFinite(span) ? String(span) : "all");
/** The sweep runs at most once a minute. */
const QUIET_KEY = "skiff.recorder.quiet";
/** The quiet lanes show: the person picked it in the row. Default: they hide. */
const keptQuiet = () => localStorage.getItem(QUIET_KEY) === "show";
const keepQuiet = (show: boolean) => (show ? localStorage.setItem(QUIET_KEY, "show") : localStorage.removeItem(QUIET_KEY));

const SWEEP = 60_000;
/** The least width of a turn on a Skipper lane (fleet, project, Other), in px at zoom 1. */
const SKIPPER_TICK = 3;
/** Under a Skipper lane's blocks: the room for its turns, in px at zoom 1. */
const FOOT = 11;
/** A block's side padding, the gap between its words, the result icon, and the least room for a cut name, in px at zoom 1. */
const PAD = 8;
const GAP = 8;
const ICON = 14;
const NAME_LEAST = 60;
/** From this height on, in px at zoom 1, a block has a second line. */
const TWO_LINES = 38;
const MSG_MAX = 120;

type Line = { kind: "host"; key: string; host: string } | { kind: "lane"; key: string; lane: M.Lane; host: RecHost };

/** A block's row as the Ledger sees it, and its Host. */
interface MarkInfo {
  /** How it stands: its block's ground. */
  tone: "done" | "work" | "ask" | "failed" | "unsent";
  mark: M.TaskMark;
  /** The RecHost's key. */
  hst: string;
  r: Entry;
  look: Look;
  planTitle: string | null;
  /** A hand-off's tasks: reported, and in all. */
  reported: { count: number; total: number } | null;
}

/** The range control's arrows: earlier and later. */
const EARLIER_ICON = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M6.5 1.5 3 5l3.5 3.5"/></svg>';
const LATER_ICON = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M3.5 1.5 7 5 3.5 8.5"/></svg>';

const SVG = "http://www.w3.org/2000/svg";
/** The result icon, as on a Ledger row. */
const RESULT_ICON = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M2 .65h4L8.35 3v6.35H2z"/><path d="M5.8.65V3.2h2.55"/></svg>';

/** Words in a block, in the lane's px: they stay between `a` and `b`, and in view while the lane moves. */
interface Words {
  el: HTMLElement;
  a: number;
  b: number;
  w: number;
  /** Where they draw, from the window's start. */
  x: number;
  /** The move and the scale a drag gave them. */
  move: string;
  un: string;
}

/** A part of a block: work or an exited agent at its foot, a wait, or the time before the send. */
interface Part {
  cls: string;
  x0: number;
  x1: number;
  seg: M.Seg | null;
}

/** A block's node: its parts, and its words. */
interface BlockNode {
  el: HTMLElement;
  parts: HTMLElement[];
  words: HTMLElement;
  sig: string;
}

export function createRecorder(dom: { parent: HTMLElement; search: HTMLInputElement; appZoom: () => number; focusBoard: () => void; hosts: () => RecHost[] }) {
  const { parent, search, appZoom } = dom;
  const root = h("div", "rec");
  root.hidden = true;
  const main = h("div", "rec-main");
  const scroll = h("div", "rec-scroll");
  const head = h("div", "rec-head");
  const headName = h("div", "rec-head-name");
  const axis = h("div", "rec-axis");
  // The tick labels, in a track a navigator drag moves as one transform.
  const axisTrack = h("div", "rec-axis-track");
  axis.append(axisTrack);
  head.append(headName, axis);
  const body = h("div", "rec-body");
  body.setAttribute("role", "tree");
  body.setAttribute("aria-label", t("recorder.lanesAria"));
  const nowLine = h("div", "rec-now");
  // The send ticks: over the lanes, under the labels; a navigator drag moves them as one transform.
  const sendsClip = h("div", "rec-sends");
  const sendsEl = h("div", "rec-sends-track");
  sendsClip.append(sendsEl);
  body.append(nowLine, sendsClip);
  scroll.append(head, body);
  // The navigator, one row: the range control, the strip, the window's label, the quiet lanes.
  const bar = h("div", "rec-bar");
  const label = h("div", "rec-window");
  // The range control: the strip's span, and a step earlier or later.
  const rangeBar = h("div", "rec-range");
  rangeBar.setAttribute("role", "group");
  rangeBar.setAttribute("aria-label", t("recorder.rangeAria"));
  const rangeBtn = (cls: string, name: string) => {
    const b = h("button", "rec-range-btn" + cls);
    b.type = "button";
    b.setAttribute("aria-label", name);
    return b;
  };
  const earlier = rangeBtn(" step", t("recorder.earlier"));
  earlier.innerHTML = EARLIER_ICON;
  earlier.title = t("recorder.earlier");
  const later = rangeBtn(" step", t("recorder.later"));
  later.innerHTML = LATER_ICON;
  later.title = t("recorder.later");
  const spanBtns = M.NAV_SPANS.map((v) => {
    const b = rangeBtn("", "");
    b.dataset.span = String(v);
    return b;
  });
  // The quiet lanes: how many hide, a press shows them, the next hides them.
  const quietBtn = h("button", "rec-quiet");
  quietBtn.type = "button";
  rangeBar.append(earlier, ...spanBtns, later);
  const strip = h("div", "rec-strip");
  // The columns, the ranges not read yet, now, and the window.
  const cols = h("div", "rec-strip-cols");
  const colsTrack = h("div", "rec-strip-track");
  const chart = document.createElementNS(SVG, "svg");
  const [colDay, colWork, colWait, colFail] = ["day", "work", "wait", "fail"].map((k) => {
    const p = document.createElementNS(SVG, "path");
    p.setAttribute("class", `rec-col-${k}`);
    chart.append(p);
    return p;
  });
  colsTrack.append(chart);
  cols.append(colsTrack);
  const stripNow = h("div", "rec-strip-now");
  const box = h("div", "rec-box");
  box.tabIndex = 0;
  box.setAttribute("role", "slider");
  box.setAttribute("aria-label", t("recorder.navAria"));
  box.append(h("span", "rec-handle l"), h("span", "rec-handle r"));
  strip.append(cols, stripNow, box);
  bar.append(rangeBar, strip, label, quietBtn);
  main.append(bar, scroll);
  root.append(main);
  parent.append(root);

  // ---- State ----

  let win: M.Win = { len: keptLen(), at: Date.now(), follow: true };
  /** Every lane the data can show, in Host order, then the tree's order. */
  let lanes: M.Lane[] = [];
  /** The lanes that show: the set changes only at a window move, a session start and the sweep. */
  let set = new Set<string>();
  let lines: Line[] = [];
  /** The quiet lanes show, as the row's control says. */
  let showQuiet = keptQuiet();
  /** The quiet lanes of the window, and how many of them hide in each Host block. */
  let quietCount = 0;
  let hiddenBy = new Map<string, number>();
  /** The pointer's y over the lanes, in client px; `null`: it is elsewhere. A new set keeps the lane under it in place. */
  let pointerY: number | null = null;
  /** The rows of each lane's blocks. */
  let stacks = new Map<string, { at: Map<string, M.Place>; rows: number }>();
  /** Each group's sum for the window, by its head lane. */
  let sums = new Map<string, M.Sum>();
  /** The Hosts of the last rebuild, by key; `framed`: each block has its head. */
  let hostsNow = new Map<string, RecHost>();
  let framed = false;
  /** Per Host: the states this view saw, by run key, and the sessions it saw, by run key. */
  const seen = new Map<string, Map<string, M.Point[]>>();
  const held = new Map<string, Map<string, SessionInfo>>();
  const logs = new Map<string, LogCache>();
  let opened = Date.now();
  let tops: number[] = [];
  let heights: number[] = [];
  /** The start of the reach: the session log's retention, from each Host's `log_days`. */
  let reachStart = Date.now() - M.LOG_DAYS * DAY;
  let retentionDays: (number | undefined)[] = [];
  let oldestStart = Infinity;
  /** The lit lane, or the lit block's key. */
  let lit: string | null = null;
  /** The lit block's lane, so the light falls back to it when the row goes. */
  let litLane: string | null = null;
  let dataSig = "";
  /** Changes with the data, so the strip counts its columns again. */
  let dataGen = 0;
  let lastTimeDraw = 0;
  let lastSweep = 0;
  /** The next rebuild works the lane set out again, not only adds to it. */
  let full = true;
  let dragging = false;
  let hover = false;
  let shown = false;
  /** The tasks, by key, and by the lane they draw on, in send order. */
  const marks = new Map<string, MarkInfo>();
  let marksByLane = new Map<string, M.TaskMark[]>();
  type LaneNode = { history?: SVGSVGElement; el: HTMLElement; sig: string; h: number; track: HTMLElement; sum: HTMLElement | null; sumSig: string; segs: HTMLElement[]; marks: HTMLElement[]; blocks: BlockNode[]; words: Words[] };
  const nodes = new Map<string, LaneNode>();
  let matched: Set<string> | null = null;

  let rootWidth = 0;
  let zoom = 1;
  const z = () => zoom;
  const narrow = () => rootWidth > 0 && rootWidth < 600 * zoom;
  const nameW = () => (narrow() ? 72 : 400) * z();
  const timeW = () => Math.max(1, drawnWidth - nameW());

  function readViewport() {
    zoom = appZoom();
    rootWidth = root.clientWidth;
    drawnWidth = scroll.clientWidth;
    drawnHeight = scroll.clientHeight || 800;
  }

  // ---- Words ----

  function dur(ms: number): string {
    const d = M.durParts(ms);
    if (d.d) return d.h ? t("recorder.dur.dh", { d: d.d, h: d.h }) : tn("recorder.dur.d", d.d);
    if (!d.h && !d.m) return tn("recorder.dur.s", d.s);
    if (!d.h) return tn("recorder.dur.m", d.m);
    return d.m ? t("recorder.dur.hm", { h: d.h, m: d.m }) : tn("recorder.dur.h", d.h);
  }

  const KIND: Record<string, () => string> = { permission: () => t("recorder.kindPermission"), question: () => t("recorder.kindQuestion"), auth: () => t("recorder.kindAuth") };
  const CAUSE: Record<string, () => string> = { prompt: () => t("recorder.waitPrompt"), title: () => t("recorder.waitTitle"), bell: () => t("recorder.waitBell") };

  /** A wait's words: "permission: Bash …", "question", or the cause of a screen wait. */
  function waitText(s: { cause: string | null; kind: string | null; msg: string | null }): string {
    if (s.kind) {
      const kind = KIND[s.kind]?.() ?? s.kind;
      const msg = s.msg?.replace(/\s+/g, " ").trim().slice(0, MSG_MAX);
      return msg ? t("recorder.waitKind", { kind, msg }) : kind;
    }
    return (s.cause && CAUSE[s.cause]?.()) || t("state.waiting");
  }

  /** The lane's state now, in words. */
  function stateWord(l: M.Lane): string {
    const p = M.stateNow(l);
    if (p?.state === "shell") return t("skippers.wordExited");
    if (l.live && l.live.state !== "done") return t(l.live.state === "working" ? "state.working" : l.live.state === "waiting" ? "state.waiting" : "state.idle");
    const lastRun = l.runs[l.runs.length - 1];
    if (lastRun?.lost) return t("recorder.lost");
    return lastRun ? t("state.done") : "";
  }

  /** A task's sender: Admiral, or the owning Skipper. */
  const senderName = (owner: string) => (owner === "grand" ? skiffAgentName() : `${scopeName(owner)} ${skipperWord()}`);

  /** The row is in the Ledger's Finished: its click follows Finished's rules. */
  const finished = (r: Entry) => r.bucket === "finished";

  /** A block's words after its title: the need word now, the outcome, and the chips that are words. Each from its field. */
  function markWords(x: MarkInfo): [string, string, 1 | 2][] {
    const { r, look } = x;
    const out: [string, string, 1 | 2][] = [];
    const need = !finished(r) && r.state !== "done" ? needWord(look.st) : null;
    if (need) out.push(["rec-w", need, 1]);
    if (r.outcome === "failed") out.push(["rec-w f", t("recorder.failed"), 1]);
    else if (r.outcome === "interrupted") out.push(["rec-w", t("recorder.interrupted"), 1]);
    else if (r.outcome === "unobserved") out.push(["rec-w", t("recorder.unobserved"), 1]);
    if (r.gone_at && !need) out.push(["rec-w", t("ledger.needGone"), 1]);
    if (!r.result_exists && r.flushed_at) out.push(["rec-w", t("ledger.resultFlushed"), 2]);
    if (r.elsewhere) out.push(["rec-w", t("ledger.elsewhere"), 1]);
    if (x.reported) out.push(["rec-w", t("recorder.reportedOf", x.reported), 2]);
    else if (r.kind === "handoff" && r.reported_at) out.push(["rec-w", t("recorder.reported"), 2]);
    return out;
  }

  /** The words before them: "sent ×N", the plan's title on its first task, then the title. */
  function markLead(x: MarkInfo): string[] {
    const n = x.r.sends ?? 0;
    return [...(n > 1 ? [t("recorder.sentAgain", { count: n })] : []), ...(x.planTitle ? [x.planTitle] : []), titleOf(x.r)];
  }

  /** A stretch's state in words. */
  const stretchWord = (s: M.StretchState) => t(s === "pending" ? "recorder.pending" : s === "sent" ? "recorder.sent" : s === "blocked" ? "ledger.needBlocked" : "state.done");

  /** A block's accessible name and title: the title, the state, its start and end, the outcome, the commit, the sender. */
  function markSaid(x: MarkInfo, now: number): string[] {
    const { mark: m, look, r } = x;
    const state = m.pending ? t("recorder.pending") : needWord(look.st) && !finished(r) && r.state !== "done" ? needWord(look.st)! : m.end !== null ? t("state.done") : t("state.working");
    const span = t("recorder.span", { start: clockTime(m.start), end: clockTime(m.end ?? now) });
    const words = markWords(x).map(([, w]) => w).filter((w) => w !== state);
    const parts = m.stretches.map((s) => t("recorder.stretch", { state: stretchWord(s.state), start: clockTime(s.from) }));
    return [...markLead(x), state, span, dur((m.end ?? now) - m.start), ...parts, ...words, ...(r.commit_ref ? [r.commit_ref] : []), senderName(r.owner)];
  }

  /** A block's word, with the class it draws with. */
  type Word = M.LabelPart & { cls: string };

  // Text widths, measured once for each text: 13px, the axis font or the blocks' font.
  // Measuring on an offscreen canvas does not force layout of the lanes.
  const measureCtx = (typeof OffscreenCanvas === "undefined" ? null : new OffscreenCanvas(1, 1).getContext("2d"))
    ?? document.createElement("canvas").getContext("2d");
  const widths = new Map<string, number>();
  const fonts = { mono: "", ui: "" };
  let measuredFont = "";
  /** Reads the fonts at the zoom. A draw calls it once. */
  function readFonts() {
    const css = getComputedStyle(document.documentElement);
    const mono = `${13 * z()}px ${css.getPropertyValue("--mono").trim() || "monospace"}`;
    const ui = `500 ${13 * z()}px ${css.getPropertyValue("--font").trim() || "sans-serif"}`;
    if (mono === fonts.mono && ui === fonts.ui) return;
    Object.assign(fonts, { mono, ui });
    widths.clear();
  }
  function textW(text: string, font: "mono" | "ui" = "mono"): number {
    const key = font + text;
    let w = widths.get(key);
    if (w === undefined) {
      if (measureCtx && measuredFont !== fonts[font]) measureCtx.font = measuredFont = fonts[font];
      // One px of slack, so a measured fit is never cut by rounding.
      w = Math.ceil((measureCtx?.measureText(text).width ?? text.length * 7.8 * z()) + 1);
      widths.set(key, w);
    }
    return w;
  }

  /** A task's words: the title, the tier 1 words, then the tier 2 words and the commit. */
  function markParts(x: MarkInfo, stalled: boolean): Word[] {
    const n = x.r.sends ?? 0;
    const word = (id: string, text: string, tier: 0 | 1 | 2, cls: string): Word => ({ id, text, tier, w: textW(text, "ui"), cls });
    const out = [word("title", titleOf(x.r), 0, "rec-w t")];
    if (x.planTitle) out.push(word("plan", x.planTitle, 2, "rec-w"));
    if (n > 1) out.push(word("sent", t("recorder.sentAgain", { count: n }), 2, "rec-w"));
    // The amber part says "asks approval" or "blocked" already.
    const said = x.look.st === "approval" || x.mark.stretches.some((q) => q.state === "blocked") ? needWord(x.look.st) : null;
    markWords(x).filter(([, text]) => text !== said).forEach(([cls, text, tier], i) => out.push(word(`w${i}`, text, tier, cls)));
    if (stalled) out.push(word("stalled", t("recorder.stalled"), 1, "rec-w"));
    const commit = x.r.commit_ref?.slice(0, 7);
    if (commit) out.push({ id: "commit", text: commit, tier: 2, w: textW(commit), cls: "rec-commit" });
    return out;
  }

  /** A click on the block opens its result, as its icon does. */
  const opensResult = (x: MarkInfo) => !!x.r.result_exists && x.tone !== "ask";

  /** The second line: when it started and ended, and how long it took. With less room, how long alone. */
  function timesText(m: M.TaskMark, end: number | null, now: number, room: number): string {
    const stop = end ?? now;
    const stamp = M.crossesDay(m.start, stop, zoneOffset(stop)) ? dateTime : clockTime;
    const span = dur(stop - m.start);
    const full = end === null ? t("recorder.since", { start: stamp(m.start), span }) : t("recorder.window", { start: stamp(m.start), end: stamp(stop), span });
    return [full, span].find((x) => textW(x, "ui") <= room) ?? "";
  }

  /**
   * Writes a block's words in the best clear part of it: the first one that
   * holds the whole name, else the widest. Where no name fits, the result
   * icon stands alone. `null`: nothing fits. The answer is where the words go.
   */
  function blockWords(b: BlockNode, x: MarkInfo, clear: [number, number][], tall: boolean, end: number | null, now: number, stalled: boolean): Omit<Words, "el" | "x" | "move" | "un"> | null {
    const u = z();
    const parts = markParts(x, stalled);
    const icon = x.r.result_exists ? ICON * u : 0;
    // In a high block the icon stands in the second line, after the times.
    const beside = icon && !tall ? icon + GAP * u : 0;
    const need = parts[0].w + beside + 2 * PAD * u;
    const at = clear.find(([a, c]) => c - a >= need) ?? clear.reduce<[number, number] | null>((m, c) => (!m || c[1] - c[0] > m[1] - m[0] ? c : m), null);
    if (!at) return null;
    const width = at[1] - at[0];
    const fit = M.fitWords(parts, width - 2 * PAD * u, GAP * u, NAME_LEAST * u, beside);
    if (!fit && (!icon || width < icon + 4 * u)) return null;
    const alone = !fit;
    const times = fit && tall ? timesText(x.mark, end, now, width - 2 * PAD * u - (icon ? icon + GAP * u : 0)) : "";
    const iconAt = !icon ? 0 : alone || fit.icon ? 1 : tall ? 2 : 0;
    const sig = JSON.stringify([x.mark.key, fit?.parts.map((p) => [p.id, p.text]), iconAt, times]);
    if (b.sig !== sig) {
      b.sig = sig;
      const row = h("span", "rec-l1");
      const row2 = h("span", "rec-l1 rec-l2");
      for (const p of fit?.parts ?? []) {
        const sp = h("span", p.cls, p.text);
        if (p.id === "commit") sp.title = x.r.commit_ref!;
        row.append(sp);
      }
      if (times) row2.append(h("span", "rec-w", times));
      if (iconAt) {
        const file = h("button", "rec-result");
        file.type = "button";
        file.tabIndex = -1;
        file.innerHTML = RESULT_ICON;
        file.title = t("ledger.openResult");
        file.setAttribute("aria-label", t("ledger.openResult"));
        file.dataset.key = x.mark.key;
        (iconAt === 1 ? row : row2).append(file);
      }
      b.words.replaceChildren(row, ...(times || iconAt === 2 ? [row2] : []));
    }
    const pad = alone ? Math.floor((width - icon) / 2) : PAD * u;
    const used = alone ? icon : fit.cut ? width - 2 * pad : Math.max(need - 2 * PAD * u, textW(times || " ", "ui"));
    b.words.style.maxWidth = `${Math.max(0, width - 2 * pad)}px`;
    return { a: at[0] + pad, b: at[1] - pad, w: used };
  }

  /** Writes a wait's words: how long it took, and what it asked where there is room. */
  function waitWords(parent: HTMLElement, s: M.Seg, x0: number, x1: number, tall: boolean, words: Words[]) {
    const u = z();
    const room = x1 - x0 - 2 * PAD * u;
    const time = room > 0 ? dur(s.to - s.from) : "";
    const tw = time ? textW(time, "ui") : 0;
    let el = parent.firstElementChild as HTMLElement | null;
    if (room <= 0 || tw > room) {
      el?.remove();
      return;
    }
    el ??= parent.appendChild(h("span", "rec-words"));
    const what = s.kind && s.msg ? s.msg.replace(/\s+/g, " ").trim().slice(0, MSG_MAX) : waitText(s);
    const ask = tall ? room >= NAME_LEAST * u || textW(what, "ui") <= room : room - tw - GAP * u >= Math.min(textW(what, "ui"), NAME_LEAST * u);
    const sig = JSON.stringify([time, ask ? what : "", tall]);
    if (el.dataset.sig !== sig) {
      el.dataset.sig = sig;
      const row = h("span", "rec-l1");
      row.append(h("span", "rec-w b", time));
      if (ask && !tall) row.append(h("span", "rec-w t", what));
      el.replaceChildren(row, ...(ask && tall ? [h("span", "rec-l2", what)] : []));
    }
    el.style.maxWidth = `${Math.max(0, room)}px`;
    const w = Math.min(room, Math.max(tw, ask ? (tall ? textW(what, "ui") : tw + GAP * u + textW(what, "ui")) : 0));
    words.push(placeWords(el, x0, { a: x0 + PAD * u, b: x1 - PAD * u, w }));
  }

  /** A worker's name: the pane name while it runs, else the log's, else its agent. */
  const workerName = (l: M.Lane) => (l.live ? taskTitle(l.live) : l.name || l.agent || (l.id ?? "").slice(0, 8));
  const laneName = (l: M.Lane) => (l.kind === "worker" ? workerName(l) : l.kind === "other" ? t("recorder.other") : l.name);

  // ---- Sessions: what the view sees ----

  /** The session runs an agent, or ran one. */
  const liveAgent = (s: SessionInfo) => !["shell", "other"].includes(agentKind(s)) || !!s.was;

  /** Notes each live session's state at `now`, and an exit for each session the view saw that is gone. */
  function observe(hst: RecHost, now: number) {
    const sn = seen.get(hst.key) ?? new Map<string, M.Point[]>();
    const hd = held.get(hst.key) ?? new Map<string, SessionInfo>();
    seen.set(hst.key, sn);
    held.set(hst.key, hd);
    const live = new Set<string>();
    for (const s of sessions.values()) {
      if (s.peek) continue;
      const key = M.runKey(s.id, s.started_at);
      live.add(key);
      hd.set(key, s);
      M.track(sn, key, M.livePoint(s, now, M.shellNow(s)));
    }
    for (const key of hd.keys()) if (!live.has(key)) M.track(sn, key, { at: now, state: "exit" });
  }

  /** The heads in the tree's order: Admiral, then each section's fleet and projects. */
  function groups(): M.Group[] {
    const out: M.Group[] = [{ scope: "grand", kind: "admiral", name: skiffAgentName() }];
    for (const sec of treeSections(false)) {
      if (sec.fleet) out.push({ scope: `fleet:${sec.fleet}`, kind: "fleet", name: sec.fleet });
      for (const p of sec.projects) out.push({ scope: p.name, kind: "project", name: p.name });
    }
    return out;
  }

  /** What the lanes show, in every Host, so an unchanged tick does not rebuild them. */
  function signature(): string {
    const per = dom.hosts().map((hst) => [hst.key, hst.up, hst.gen, logs.get(hst.key)?.version ?? 0, hst.up && hst.within(() => {
      const ss = [...sessions.values()].map((s) => [s.id, s.state, s.started_at, s.name, s.title, s.label, s.foreground_program, s.waiting_cause, s.program_status?.kind, s.program_status?.msg, s.program_status?.stalled, s.skipper, s.coordinator, s.agent_exit, s.was?.agent, s.cwd, s.command, s.role, !!s.resume, !!s.peek]);
      return [ss, ledgerRows().length, ledgerGen, groups(), S.projects.map((p) => [p.name, p.worktrees.map((w) => w.path)])];
    })]);
    // The zoom and the width change the grid: a change lays it out again.
    return JSON.stringify([per, search.value, z(), rootWidth, drawnWidth, drawnHeight]);
  }

  /** The Host's task and hand-off rows as the model places them. A schedule's run has no block. */
  function taskIns(rows: readonly Entry[], log: M.SessionLog | null = null): M.TaskIn[] {
    const byUid = new Map(rows.map((r) => [r.uid, r]));
    // The history comes with the log's rows: the Ledger panel's rows have none.
    const changes = new Map((log?.tasks ?? []).map((r) => [r.uid, r.changes]));
    const out: M.TaskIn[] = [];
    for (const r of rows) {
      if (r.kind === "plan" || r.schedule) continue;
      const sent = Date.parse(r.sent_at);
      if (Number.isNaN(sent)) continue;
      // A done task ends at `updated_at` (it can end late); a hand-off at `closed_at`.
      const stamp = r.kind === "handoff" ? r.closed_at ?? (r.state === "done" ? r.updated_at : null) : r.state === "done" ? r.updated_at : null;
      const end = stamp ? Date.parse(stamp) : NaN;
      const parent = r.parent ? byUid.get(r.parent) : undefined;
      out.push({
        uid: r.uid, kind: r.kind, owner: r.owner, project: r.project, pane_id: r.pane_id, pane_gen: r.pane_gen, sent,
        end: Number.isNaN(end) ? null : Math.max(sent, end), pending: r.state === "pending", elsewhere: !!r.elsewhere,
        plan: parent?.kind === "plan" ? parent.uid : null,
        changes: changes.get(r.uid), changesFrom: log?.changes_from ?? null,
      });
    }
    return out;
  }

  /** The Host's rows for the blocks: the Ledger panel's, and the work of the windows read that the panel no longer keeps. */
  function workRows(c: LogCache | undefined): readonly Entry[] {
    const panel = ledgerRows();
    const read = c?.log?.tasks;
    if (!read?.length) return panel;
    const have = new Set(panel.map((r) => r.uid));
    const hostId = pageRoute()?.host ?? undefined;
    const more = read.filter((r) => !have.has(r.uid)).map((r) => ({ ...r, hostId }));
    return more.length ? [...panel, ...more] : panel;
  }

  /** How a task stands. An open task whose pane went or exited is over: gray, with its need in words. */
  function toneOf(m: M.TaskMark, r: Entry, lk: Look): MarkInfo["tone"] {
    if (r.outcome === "failed") return "failed";
    if (m.end !== null) return "done";
    if (m.pending) return "unsent";
    return lk.st === "blocked" || lk.st === "approval" ? "ask" : lk.st === "sent" ? "work" : "done";
  }

  function rebuild(now: number) {
    const hosts = dom.hosts();
    hostsNow = new Map(hosts.map((x) => [x.key, x]));
    framed = hosts.length > 1 || (hosts.length === 1 && !hosts[0].up);
    const all: M.Lane[] = [];
    marks.clear();
    oldestStart = Infinity;
    retentionDays = [];
    for (const hst of hosts) {
      if (!hst.up) continue;
      const key = framed ? hst.key : "";
      const block = hst.within(() => {
        observe(hst, now);
        const c = logs.get(hst.key);
        const rows = workRows(c);
        for (const r of rows) {
          const at = Date.parse(r.sent_at);
          if (Number.isNaN(at)) continue;
          oldestStart = Math.min(oldestStart, at);
        }
        retentionDays.push(c?.log?.log_days ?? undefined);
        const hd = held.get(hst.key)!;
        const live = [...sessions.values()].filter((s) => !s.peek);
        const liveKeys = new Set(live.map((s) => M.runKey(s.id, s.started_at)));
        const tasks = taskIns(rows, c?.log ?? null);
        const ls = M.buildLanes({
          host: key, log: c?.log ?? null, live, gone: [...hd].filter(([k]) => !liveKeys.has(k)).map(([, s]) => s),
          seen: seen.get(hst.key)!, opened, groups: groups(),
          projectOf: (cwd, known) => known ?? locate(S.projects, cwd)?.project.name ?? null,
          isAgent: (p) => !!agentProgram(p), liveAgent,
          tasked: new Set(rows.map((r) => r.pane_id).filter((x): x is string => !!x)), admiral: skiffAgentName(), tasks,
        });
        const byUid = new Map(rows.map((r) => [r.uid, r]));
        for (const m of M.placeTasks(ls, tasks, key)) {
          const r = byUid.get(m.uid)!;
          const kids = r.kind === "handoff" ? rows.filter((k) => k.parent === r.uid && k.kind === "task") : [];
          const reported = kids.length > 1 ? { count: kids.filter((k) => k.reported_at).length, total: kids.length } : null;
          const plan = m.plan ? byUid.get(m.plan) : undefined;
          const lk = taskLook(r);
          marks.set(m.key, { tone: toneOf(m, r, lk), mark: m, hst: hst.key, r, look: lk, planTitle: m.planFirst && plan ? titleOf(plan) : null, reported });
        }
        return ls;
      });
      all.push(...block);
    }
    lanes = all;
    marksByLane = new Map();
    for (const x of marks.values()) marksByLane.set(x.mark.lane, [...(marksByLane.get(x.mark.lane) ?? []), x.mark]);
    for (const l of all) {
      for (const r of l.runs) {
        oldestStart = Math.min(oldestStart, r.start);
      }
    }
  }

  /** Each lane's tasks as the sums count them. A hand-off counts for its sender. */
  function sumTasks(now: number) {
    const out = new Map<string, { end: number | null; failed: boolean; open: "ask" | "work" | null; blocked: [number, number][] }[]>();
    for (const { mark: m, tone } of marks.values()) {
      const key = m.kind === "handoff" ? m.from : m.lane;
      if (!key) continue;
      const list = out.get(key) ?? [];
      list.push({ end: m.end, failed: tone === "failed", open: m.kind === "handoff" ? null : tone === "ask" || tone === "work" ? tone : null, blocked: m.stretches.filter((x) => x.state === "blocked").map((x) => [x.from, x.to ?? now]) });
      out.set(key, list);
    }
    return out;
  }

  /** The set of lanes for the window now: worked out again, or with the lanes that joined. Lays the lines out when it changed. */
  function updateSet(now: number) {
    const { start, end } = M.range(win, now);
    const known = new Set(lanes.map((l) => l.key));
    const base = full ? M.laneSet(lanes, start, end, now) : M.joinSet(new Set([...set].filter((k) => known.has(k))), lanes, start, end, now);
    // The quiet lanes hide. Between sweeps a quiet lane that shows stays, so no lane leaves while the window holds still.
    const quiet = M.quietLanes(lanes, base, [...marks.values()].map((x) => x.mark), start, end, now);
    const hide = showQuiet ? new Set<string>() : full ? quiet : new Set([...quiet].filter((k) => !set.has(k)));
    quietCount = showQuiet ? quiet.size : hide.size;
    hiddenBy = new Map();
    for (const l of lanes) if (hide.has(l.key)) hiddenBy.set(l.host, (hiddenBy.get(l.host) ?? 0) + 1);
    const next = hide.size ? new Set([...base].filter((k) => !hide.has(k))) : base;
    if (full) lastSweep = now;
    full = false;
    // The rows of blocks: a task sent within 6 px of the last one's end stays in its row.
    const slack = ((end - start) / timeW()) * 6 * z();
    stacks = new Map();
    for (const l of lanes) {
      const own = marksByLane.get(l.key);
      if (!own) continue;
      // An open task on a session that ended stops there.
      const over = l.kind === "worker" && !l.live ? l.runs[l.runs.length - 1]?.end ?? null : null;
      stacks.set(l.key, M.stackTasks(own.map((m) => ({ key: m.key, start: m.start, end: m.end ?? (over === null ? null : Math.max(over, m.start)) })), slack, start, end, now));
    }
    applySet(next);
  }

  function linesFor(next: Set<string>): Line[] {
    const out: Line[] = [];
    const shownLanes = M.shownLanes(lanes, next);
    for (const hst of hostsNow.values()) {
      const key = framed ? hst.key : "";
      const own = shownLanes.filter((l) => l.host === key);
      // A Host shows its head when one of its lanes shows or hides as quiet, or while it is not up.
      if (framed && (own.length || hiddenBy.get(key) || !hst.up)) out.push({ kind: "host", key: `host:${hst.key}`, host: hst.key });
      for (const l of own) out.push({ kind: "lane", key: l.key, lane: l, host: hst });
    }
    return out;
  }

  /**
   * Shows a new set of lanes. The lanes on screen stay where they are (the
   * scroll anchor), the lanes under one that enters or leaves move in one
   * move, the lit lane passes its light on when it leaves.
   */
  function applySet(next: Set<string>) {
    const before = lines;
    const oldTops = new Map(before.map((l, i) => [l.key, tops[i] ?? 0]));
    const top0 = scroll.scrollTop;
    set = next;
    lines = linesFor(next);
    // The scroll anchor: the lane under the pointer, else the first lane in view. When it leaves, the nearest lane that stays, below it first.
    const ref = pointerY !== null ? pointerY - body.getBoundingClientRect().top : top0;
    const at = before.findIndex((_, i) => tops[i] + heights[i] > ref);
    const stays = new Set(lines.map((l) => l.key));
    let anchorAt = -1;
    if (at >= 0) {
      for (let i = at; i < before.length && anchorAt < 0; i++) if (stays.has(before[i].key)) anchorAt = i;
      for (let i = at - 1; i >= 0 && anchorAt < 0; i--) if (stays.has(before[i].key)) anchorAt = i;
    }
    const anchor = anchorAt >= 0 ? before[anchorAt].key : null;
    const anchorOff = anchorAt >= 0 ? top0 - tops[anchorAt] : 0;
    const changed = before.map((l) => l.key).join("\n") !== lines.map((l) => l.key).join("\n");
    // A lit block whose row went passes the light to its lane; one whose lane leaves passes it as the lane would.
    const litMark = lit ? marks.get(lit) : undefined;
    if (lit && !litMark && litLane && !lines.some((l) => l.key === lit)) lit = litLane;
    const litOn = litMark ? litMark.mark.lane : lit;
    if (litOn && !lines.some((l) => l.key === litOn)) {
      const old = before.flatMap((l) => (l.kind === "lane" ? [l.lane] : []));
      lit = M.passLight(old, next, litOn);
    }
    if (!lit || !marks.has(lit)) litLane = null;
    layout();
    if (!changed) return;
    // The scroll anchor: the first lane in view keeps its place.
    const ai = anchor ? lines.findIndex((l) => l.key === anchor) : -1;
    if (ai >= 0 && tops[ai] + anchorOff !== top0) scroll.scrollTop = tops[ai] + anchorOff;
    if (still()) return;
    const top1 = scroll.scrollTop;
    lines.forEach((l, i) => {
      const was = oldTops.get(l.key);
      const n = nodes.get(l.key);
      if (was === undefined || !n) return;
      const dy = was - top0 - (tops[i] - top1);
      if (Math.abs(dy) >= 1) n.el.animate([{ transform: `translateY(${dy}px)` }, { transform: "none" }], move());
    });
  }

  function matchText(l: Line): string {
    if (l.kind === "host") return "";
    const x = l.lane;
    return [laneName(x), x.agent ?? "", x.id ?? "", x.live?.id ?? ""].join(" ");
  }

  // ---- Layout ----

  const rowsOf = (l: Line) => stacks.get(l.key)?.rows ?? 1;

  function heightOf(l: Line): number {
    if (l.kind === "host") return 40 * z();
    const k = l.lane.kind;
    if (k === "worker") return rowsOf(l) * M.LANE_H * z();
    return ((k === "admiral" || k === "fleet" ? 56 : 48) + (rowsOf(l) - 1) * 24) * z();
  }

  /** Where row `i` of a lane's blocks stands, in px from the lane's top. A Skipper lane keeps its foot for its turns. */
  function rowAt(l: M.Lane, laneH: number, i: number): { top: number; h: number } {
    const n = stacks.get(l.key)?.rows ?? 1;
    const worker = l.kind === "worker";
    const pad = (worker ? 1 : 2) * z();
    const top = worker ? 0 : 3 * z();
    const each = (laneH - (worker ? 0 : top + FOOT * z())) / n;
    return { top: Math.round(top + Math.min(i, n - 1) * each + pad), h: Math.round(each - 2 * pad) };
  }

  function layout() {
    tops = [];
    heights = [];
    let y = 0;
    for (const l of lines) {
      tops.push(y);
      const hgt = heightOf(l);
      heights.push(hgt);
      y += hgt;
    }
    body.style.height = `${y}px`;
    const q = search.value.trim();
    matched = q ? new Set(lines.filter((l) => fuzzy(q, matchText(l)) >= 0).map((l) => l.key)) : null;
  }

  // ---- Lines ----

  const FACE: Record<string, number> = { admiral: 40, fleet: 40, project: 36 };

  function laneSig(l: M.Lane, hostKey: string): string {
    const s = l.live;
    const face = l.face ? faceSig(l.kind === "admiral" ? null : l.scope) : null;
    return JSON.stringify([hostKey, l.kind, laneName(l), l.agent, face, s?.id, s?.state, s?.foreground_program, s?.title, s?.label, z(), narrow()]);
  }

  function drawLane(el: HTMLElement, l: M.Lane) {
    const worker = l.kind === "worker";
    el.className = `rec-line rec-lane k-${l.kind}`;
    el.setAttribute("aria-level", String((framed ? 2 : 1) + (worker ? 1 : 0)));
    const name = h("div", "rec-name");
    const sum = h("div", "rec-sum");
    if (worker) {
      name.append(l.live ? agentIcon(l.live, 13) : programIcon(l.agent, 13), h("span", "rec-lane-name", workerName(l)));
      name.title = [workerName(l), l.agent ?? "", (l.id ?? "").slice(0, 8)].filter(Boolean).join(" · ");
    } else {
      const px = FACE[l.kind];
      if (l.face && px) {
        const f = skipperFace(l.kind === "admiral" ? null : l.scope, px);
        // A face with no running Skipper, or a done one, does not move.
        if (!l.live || l.live.state === "done") f.classList.add("still");
        name.append(f);
      }
      const who = h("div", "rec-who");
      who.append(h("span", "rec-lane-name", laneName(l)), sum);
      name.append(who);
      if (l.id) name.title = [laneName(l), l.agent ?? "", l.id.slice(0, 8)].filter(Boolean).join(" · ");
    }
    const time = h("div", "rec-time");
    const track = h("div", "rec-track");
    time.append(track);
    el.replaceChildren(name, time);
    return { track, sum: worker ? null : sum };
  }

  /** A head's sum for the window: what needs the person, what failed and what works first, then what is done and how long it waited. */
  function sumWords(l: M.Lane): [string, string][] {
    const own = l.scope && l.live ? skipperStateWord(l.scope) : null;
    const s = sums.get(l.key);
    const out: [string, string][] = [];
    if (own?.key === "watch-failed") out.push(["f", own.text]);
    if (s?.needs) out.push(["w", tn("ledger.needsYou", s.needs)]);
    if (s?.failed) out.push(["f", tn("recorder.sumFailed", s.failed)]);
    if (s?.working) out.push(["r", tn("recorder.sumWorking", s.working)]);
    if (s?.done) out.push(["", tn("recorder.sumDone", s.done)]);
    if (s && s.waited >= MINUTE) out.push(["", t("recorder.sumWaited", { time: dur(s.waited) })]);
    if (own?.key === "exited") out.push(["", own.text]);
    return out;
  }

  /** A Host block's head, framed as Crew frames a Host. */
  function drawHost(el: HTMLElement, l: Extract<Line, { kind: "host" }>) {
    el.className = "rec-line rec-host";
    el.setAttribute("aria-level", "1");
    const name = h("div", "rec-name mission-host-head");
    name.append(...(hostsNow.get(l.host)?.head() ?? []));
    const hid = hiddenBy.get(l.host) ?? 0;
    if (hid) name.append(h("span", "rec-host-quiet", tn("recorder.quietHost", hid)));
    el.setAttribute("aria-label", name.textContent ?? "");
    el.replaceChildren(name, h("div", "rec-time"));
  }

  /** A wait's words for the pointer and a screen reader. */
  function waitTitle(el: HTMLElement, s: M.Seg) {
    const text = waitText(s);
    const start = clockTime(s.from);
    const time = dur(s.to - s.from);
    setAttr(el, "title", `${text} · ${start} · ${time}`);
    setAttr(el, "aria-label", t("recorder.waitLabel", { wait: text, start, time }));
  }

  /** Where words stand with the window's start at `view`: at their start, else at the window's edge, up to their end. */
  const wordsAt = (w: Pick<Words, "a" | "b" | "w">, view: number, k = 1, pad = PAD * z()) => Math.min(Math.max(w.a, view + (view > w.a ? pad / k : 0)), Math.max(w.a, w.b - w.w / k));

  /** Puts words in their box, which starts at `x0`. */
  function placeWords(el: HTMLElement, x0: number, at: Omit<Words, "el" | "x" | "move" | "un">): Words {
    const x = wordsAt(at, 0);
    el.style.left = `${x - x0}px`;
    if (el.style.translate) el.style.translate = "";
    if (el.style.scale) el.style.scale = "";
    return { ...at, el, x, move: "", un: "" };
  }

  /** A pool of children of one class: the first `n` stay, the rest go. */
  function pool(list: HTMLElement[], n: number, parentEl: HTMLElement, cls: string) {
    while (list.length > n) list.pop()!.remove();
    while (list.length < n) {
      const el = h("span", cls);
      parentEl.append(el);
      list.push(el);
    }
  }

  /**
   * A lane at the window's scale: its blocks with their parts and words, the
   * work and the waits outside them, and a dotted end for a lost session. It
   * writes positions, and words only with `words`.
   */
  function paint(n: LaneNode, l: M.Lane, start: number, end: number, now: number, tw: number, least: number, margin: number, words = true) {
    const bars: M.Bar[] = [];
    const u = z();
    const k = tw / Math.max(1, end - start);
    const gaps = gapsOf(l.host, start - margin / k, end + margin / k);
    for (const r of l.runs) {
      const b = M.barOf(r, start, end, now, tw, least, margin, gaps);
      if (b) bars.push(b);
    }
    const segs = bars.flatMap((b) => b.segs);
    const worker = l.kind === "worker";
    // The blocks: from the send to the end, at least the least width, up to the next block in the row.
    const stack = stacks.get(l.key);
    const blocks: { m: M.TaskMark; x: M.BracketX; p: M.Place }[] = [];
    for (const m of marksByLane.get(l.key) ?? []) {
      const p = stack?.at.get(m.key);
      if (!p) continue;
      const x = M.bracketOf({ start: m.start, end: p.end }, start, end, now, tw, least, margin);
      if (!x) continue;
      x.x1 = Math.max(x.x0 + 1, Math.min(x.x1, (p.next - start) * k));
      blocks.push({ m, x, p });
    }
    // Outside the blocks: idle and an exited agent on the foot line, work as low marks, waits at their full height.
    // A Skipper's wait belongs to none of the hand-offs above it: with hand-offs on the lane it is a low mark, as its turns are.
    const low = !worker && !!stack?.at.size;
    const spans = blocks.map((b) => b.x);
    const loose: { s: M.Seg; x0: number; x1: number }[] = [];
    const tick = (worker ? 2 : SKIPPER_TICK) * u;
    for (const s of segs) {
      if (s.state === "idle" || s.state === "shell" || s.state === "unread" || !worker) loose.push({ s, x0: s.x0, x1: s.state === "working" || (low && s.state === "waiting") ? Math.max(s.x1, s.x0 + tick) : s.x1 });
      else for (const [a, b] of M.outside(s.x0, s.x1, spans)) if (b - a >= 2 || (s.state === "waiting" && b - a === s.x1 - s.x0)) loose.push({ s, x0: a, x1: b });
    }
    const sureNow = l.live?.state === "working" ? segs[segs.length - 1] : null;
    // Batch plain idle and work marks on dense worker lanes. Keep each wait and tooltip on its own element.
    let detailed = loose;
    if (worker && loose.length >= 32) {
      const paths = ["", ""];
      detailed = loose.filter(({ s, x0, x1 }) => {
        const idle = s.state === "idle";
        if (s.cause === "stalled" || (!idle && (s.state !== "working" || (s === sureNow && s.to >= now)))) return true;
        const h = idle ? 1 : 6 * u;
        // Snap position and width separately to the same subpixels as CSS boxes.
        const left = Math.trunc(x0 * 64) / 64;
        const w = Math.trunc(Math.max(1, x1 - x0) * 64) / 64;
        paths[idle ? 0 : 1] += `M${left},0v${-h}h${w}v${h}Z`;
        return false;
      });
      if (!n.history) {
        n.history = document.createElementNS(SVG, "svg");
        n.history.setAttribute("class", "rec-history");
        n.history.setAttribute("aria-hidden", "true");
        n.history.append(document.createElementNS(SVG, "path"), document.createElementNS(SVG, "path"));
        n.track.prepend(n.history);
      }
      paths.forEach((d, i) => n.history!.children[i].setAttribute("d", d));
    } else if (n.history) {
      n.history.remove();
      n.history = undefined;
    }
    pool(n.segs, detailed.length, n.track, "rec-seg");
    if (words) n.words = [];
    // With no blocks, the waits have the whole lane's height for their words.
    const lane = rowAt(l, n.h, 0);
    detailed.forEach(({ s, x0, x1 }, i) => {
      const el = n.segs[i];
      const cls = `rec-seg s-${s.state}${s.state === "working" && s.cause === "stalled" ? " stalled" : ""}${s === sureNow && s.state === "working" && s.to >= now ? " now" : ""}${low && s.state === "waiting" ? " low" : ""}`;
      if (el.className !== cls) {
        el.className = cls;
        el.replaceChildren();
        el.removeAttribute("title");
        el.removeAttribute("aria-label");
        el.removeAttribute("role");
      }
      el.style.left = `${x0}px`;
      el.style.width = `${Math.max(1, x1 - x0)}px`;
      if (!words) return;
      if (s.state === "waiting") {
        setAttr(el, "role", "img");
        waitTitle(el, s);
        if (low) return;
        waitWords(el, s, x0, x1, lane.h >= TWO_LINES * u, n.words);
      } else if (s.cause === "stalled") setAttr(el, "title", `${t("recorder.stalled")} · ${clockTime(s.from)} · ${dur(s.to - s.from)}`);
    });
    const level = (framed ? 2 : 1) + (worker ? 1 : 0) + 1;
    while (n.blocks.length > blocks.length) n.blocks.pop()!.el.remove();
    while (n.blocks.length < blocks.length) {
      const el = h("span", "rec-task");
      const w = h("span", "rec-words");
      el.append(w);
      n.track.append(el);
      n.blocks.push({ el, parts: [], words: w, sig: "" });
    }
    if (words) setAttr(n.track, "role", blocks.length ? "group" : "none");
    let from = 0;
    blocks.forEach(({ m, x, p }, i) => {
      const b = n.blocks[i];
      const { el } = b;
      const info = marks.get(m.key);
      // 1px between two blocks that touch.
      const width = Math.max(2, x.x1 - x.x0 - (x.x1 - x.x0 > 4 ? 1 : 0));
      el.style.left = `${x.x0}px`;
      el.style.width = `${width}px`;
      const parts: Part[] = [];
      const add = (cls: string, a: number, c: number, seg: M.Seg | null) => {
        const [x0, x1] = [Math.max(a, x.x0), Math.min(c, x.x0 + width)];
        if (x1 > x0) parts.push({ cls, x0, x1, seg });
      };
      for (const st of m.stretches) {
        const to = st.to ?? p.end ?? now;
        const seg = (state: M.LaneState): M.Seg => ({ x0: 0, x1: 0, state, from: st.from, to, cause: null, kind: t("ledger.needBlocked"), msg: null });
        if (st.state === "blocked") add("rec-wait", (st.from - start) * k, (to - start) * k, seg("waiting"));
        else if (st.state === "pending" && m.stretches.length > 1) add("rec-unsent", (st.from - start) * k, (to - start) * k, null);
      }
      // The states of the session under it. The Skipper's own turns stay out of a hand-off's block.
      if (worker) {
        while (from < segs.length && segs[from].x1 <= x.x0 && stack!.rows === 1) from++;
        for (let j = from; j < segs.length && segs[j].x0 < x.x1; j++) {
          const s = segs[j];
          if (s.state === "waiting") add("rec-wait", s.x0, s.x1, s);
          else if (s.state === "working") add(s.cause === "stalled" ? "rec-foot stalled" : "rec-foot", s.x0, s.x1, s);
          else if (s.state === "shell") add("rec-foot shell", s.x0, s.x1, s);
        }
      }
      while (b.parts.length > parts.length) b.parts.pop()!.remove();
      while (b.parts.length < parts.length) {
        const part = h("span");
        el.insertBefore(part, b.words);
        b.parts.push(part);
      }
      parts.forEach((q, j) => {
        const part = b.parts[j];
        if (part.className !== q.cls) {
          part.className = q.cls;
          part.replaceChildren();
          part.removeAttribute("title");
          part.removeAttribute("aria-label");
        }
        part.style.left = `${q.x0 - x.x0}px`;
        part.style.width = `${q.x1 - q.x0}px`;
      });
      if (!words || !info) return;
      const at = rowAt(l, n.h, p.row);
      const tall = at.h >= TWO_LINES * u;
      const cls = `rec-task t-${info.tone}` + (m.kind === "handoff" ? " handoff" : "") + (tall ? " tall" : "") + (m.key === lit ? " lit" : "");
      if (el.className !== cls) el.className = cls;
      el.style.top = `${at.top}px`;
      el.style.height = `${at.h}px`;
      const waits = parts.flatMap((q, j) => (q.cls === "rec-wait" ? [{ q, el: b.parts[j] }] : []));
      for (const { q, el: part } of waits) {
        waitTitle(part, q.seg!);
        waitWords(part, q.seg!, q.x0, q.x1, tall, n.words);
      }
      // The clear parts of what shows: between the waits, else between the wide ones.
      const [v0, v1] = [x.x1 > 0 ? Math.max(x.x0, 0) : x.x0, x.x0 < tw ? Math.min(x.x0 + width, tw) : x.x0 + width];
      const clear = (min: number) => M.outside(v0, v1, waits.filter(({ q }) => q.x1 - q.x0 >= min).map(({ q }) => q).sort((p1, p2) => p1.x0 - p2.x0));
      let room = clear(0);
      if (!room.some(([a, c]) => c - a >= NAME_LEAST * u)) room = clear(10 * u);
      const last = segs[segs.length - 1];
      const place = blockWords(b, info, room, tall, p.end, now, info.tone === "work" && last?.cause === "stalled");
      // Toggling hidden for every name makes WebKit restyle the page.
      b.words.style.display = place ? "" : "none";
      if (place) {
        // While the lane moves, the words can use the part of the block that is out of view now.
        const hit = room.find(([a, c]) => a <= place.a && c >= place.b);
        if (hit && hit[0] === v0) place.a -= v0 - x.x0;
        n.words.push(placeWords(b.words, x.x0, place));
      } else b.sig = "";
      el.dataset.key = m.key;
      setAttr(el, "role", "treeitem");
      setAttr(el, "aria-level", String(level));
      setAttr(el, "aria-selected", String(m.key === lit));
      const said = markSaid(info, now);
      setAttr(el, "aria-label", said.join(", "));
      setAttr(el, "title", said.join(" · "));
    });
    const lost = bars.filter((b) => b.lost);
    pool(n.marks, lost.length, n.track, "rec-lost");
    lost.forEach((b, i) => {
      n.marks[i].style.left = `${b.x1}px`;
      setAttr(n.marks[i], "title", t("recorder.lost"));
    });
    if (!words) return;
    // The lane's accessible name: the name, the agent, the state now, and its start and end.
    const r0 = l.runs[0];
    const rl = l.runs[l.runs.length - 1];
    const span = r0 ? t("recorder.span", { start: clockTime(r0.start), end: clockTime(M.runEnd(rl, now)) }) : "";
    // The hatch in words: part of the time it shows is not read yet.
    const unread = segs.some((x) => x.state === "unread") ? t("recorder.unread") : "";
    setAttr(n.el, "aria-label", [laneName(l), l.kind === "worker" ? l.agent ?? "" : "", stateWord(l), ...(n.sum ? sumWords(l).map(([, w]) => w) : []), span, unread].filter(Boolean).join(", "));
  }

  // ---- Drawing ----

  /** Rebuilds the lanes when the data changed, then draws. `force`: rebuild anyway. */
  function draw(force = false) {
    if (!shown || dragging) return;
    const now = Date.now();
    readViewport();
    const sig = signature();
    const sweep = win.follow && now - lastSweep >= SWEEP && !hover;
    const rebuildModel = force || sweep || sig !== dataSig;
    if (rebuildModel || full) {
      if (sig !== dataSig) dataGen++;
      dataSig = sig;
      if (sweep) full = true;
      if (rebuildModel) rebuild(now);
      reachStart = M.reachOf(retentionDays, now, oldestStart);
      updateSet(now);
      drawLines(now);
      readLogs(now);
    } else if (win.follow && now - lastTimeDraw >= M.tickEvery(win.len)) drawLines(now);
  }

  /** The person moved the window: the set is worked out again at once. */
  function moved() {
    full = true;
    draw();
  }

  let firstDrawn = 0;
  let lastDrawn = -1;
  let drawnHeight = 0;
  let drawnWidth = 0;
  let drawnZoom = 0;

  /**
   * Draws the lines in view and the timeline at `now`. `margin`: px past each
   * edge of the timeline that bars still draw to, so a navigator drag can move
   * them as one transform.
   */
  function drawLines(now: number, margin = 0) {
    traceStep("recorder.draw", () => paintLines(now, margin));
  }

  function paintLines(now: number, margin: number) {
    lastTimeDraw = now;
    readFonts();
    drawnZoom = z();
    const { start, end } = M.range(win, now);
    const tw = timeW();
    sums = M.sumsOf(lanes, sumTasks(now), start, end, now);
    if (!margin) {
      fitLabel(now);
      flowTw = tw;
    }
    const top = scroll.scrollTop;
    const stripWidth = strip.clientWidth || 1;
    stripHeight = strip.clientHeight || 40;
    if (!margin) flowStrip = stripWidth;
    root.classList.toggle("narrow", narrow());
    root.style.setProperty("--name-w", `${nameW()}px`);
    paintRows(start, end, now, tw, margin, top);
    drawSends(start, end, now, tw, M.minBar(end - start), margin);
    drawAxis(start, end, tw, now, margin);
    drawNav(now, stripWidth);
  }

  // A wide window draws many history parts per lane. Keep a smaller scroll buffer there.
  const rowBuffer = (height: number) => win.len >= DAY ? height / 8 : height;

  function paintRows(start: number, end: number, now: number, tw: number, margin: number, top: number, refill = false) {
    const vh = drawnHeight;
    const buffer = rowBuffer(vh);
    const least = M.minBar(end - start);
    firstDrawn = lines.length;
    lastDrawn = -1;
    const keep = new Set<string>();
    if (!margin) flowLanes = [];
    for (let i = 0; i < lines.length; i++) {
      if (tops[i] + heights[i] < top - buffer || tops[i] > top + vh + buffer) continue;
      if (i < firstDrawn) firstDrawn = i;
      lastDrawn = i;
      const l = lines[i];
      keep.add(l.key);
      let n = nodes.get(l.key);
      if (n && refill) {
        if (l.kind === "lane") flowLanes.push({ n, lane: l.lane });
        continue;
      }
      if (!n) {
        const el = h("div", "rec-line");
        el.dataset.key = l.key;
        el.setAttribute("role", "treeitem");
        el.tabIndex = -1;
        n = { el, sig: "", h: 0, track: h("div"), sum: null, sumSig: "", segs: [], marks: [], blocks: [], words: [] };
        nodes.set(l.key, n);
        body.append(el);
      }
      if (l.kind === "host") {
        const sig = JSON.stringify(["host", l.key, z(), framed, hiddenBy.get(l.host) ?? 0]);
        if (sig !== n.sig) {
          n.sig = sig;
          drawHost(n.el, l);
        }
      } else {
        const node = n;
        l.host.within(() => {
          const sig = laneSig(l.lane, l.host.key);
          if (sig !== node.sig) {
            node.sig = sig;
            Object.assign(node, { ...drawLane(node.el, l.lane), history: undefined, sumSig: "", segs: [], marks: [], blocks: [], words: [] });
          }
          if (!node.sum) return;
          const say = sumWords(l.lane);
          const said = JSON.stringify(say);
          if (said === node.sumSig) return;
          node.sumSig = said;
          if (narrow()) node.sum.closest<HTMLElement>(".rec-name")!.title = [laneName(l.lane), ...say.map(([, text]) => text)].join(" · ");
          node.sum.replaceChildren(...say.map(([cls, text]) => h("span", `rec-n ${cls}`.trim(), text)));
        });
      }
      n.el.style.top = `${tops[i]}px`;
      n.el.style.height = `${heights[i]}px`;
      n.h = heights[i];
      n.el.classList.toggle("lit", l.key === lit);
      n.el.classList.toggle("dim", !!matched && !matched.has(l.key));
      // Waiting now: the name cell's amber band, as a waiting row in the tree.
      n.el.classList.toggle("band", l.kind === "lane" && l.lane.live?.state === "waiting");
      setAttr(n.el, "aria-selected", String(l.key === lit));
      if (l.kind === "lane") {
        const node = n;
        l.host.within(() => paint(node, l.lane, start, end, now, tw, least, margin));
        if (!margin) flowLanes.push({ n, lane: l.lane });
      }
    }
    for (const [k, n] of nodes) {
      if (keep.has(k)) continue;
      n.el.remove();
      nodes.delete(k);
    }
  }

  // ---- Send ticks ----

  const sendEls: HTMLElement[] = [];

  /**
   * Each send tick: a 1px line at the send, from the sender's turns to the
   * task's block. Only where both lanes show. It never
   * runs along the time axis.
   */
  function drawSends(start: number, end: number, now: number, tw: number, least: number, margin = 0) {
    const at = new Map<string, number>();
    lines.forEach((l, i) => l.kind === "lane" && at.set(l.key, i));
    const out: M.Tick[] = [];
    for (const { mark: m } of marks.values()) {
      if (!m.from) continue;
      const a = at.get(m.from);
      const b = at.get(m.lane);
      if (a === undefined || b === undefined) continue;
      const x = M.bracketOf(m, start, end, now, tw, least, margin);
      if (!x || x.open0) continue;
      const to = rowAt((lines[b] as Extract<Line, { kind: "lane" }>).lane, heights[b], stacks.get(m.lane)?.at.get(m.key)?.row ?? 0);
      const [y0, y1] = a < b ? [tops[a] + heights[a] - 4 * z(), tops[b] + to.top] : [tops[b] + to.top + to.h, tops[a] + heights[a] - 9 * z()];
      out.push({ x: x.at, from: m.from, y0, y1, pending: m.pending });
    }
    // Sends closer than 6 px from one sender merge into one tick, which keeps their count.
    const merged = M.mergeTicks(out, 6 * z());
    pool(sendEls, merged.length, sendsEl, "rec-send");
    merged.forEach((p, i) => {
      const el = sendEls[i];
      const cls = p.pending ? "rec-send pending" : "rec-send";
      if (el.className !== cls) el.className = cls;
      if (p.count > 1) {
        setAttr(el, "role", "img");
        setAttr(el, "aria-label", tn("recorder.sends", p.count));
      } else if (el.hasAttribute("role")) {
        el.removeAttribute("role");
        el.removeAttribute("aria-label");
      }
      el.style.left = `${p.x}px`;
      el.style.top = `${p.y0}px`;
      el.style.height = `${Math.max(0, p.y1 - p.y0)}px`;
    });
  }

  // ---- The flow: each frame between draws ----

  /** The lanes of the last draw, with the timeline's and the strip's width then. */
  let flowLanes: { n: LaneNode; lane: M.Lane }[] = [];
  let flowTw = 1;
  let flowStrip = 1;
  let stripHeight = 40;

  /**
   * A following window moves on every frame by position from time: only the
   * positions of the drawn spans, labels, ticks, the now line and the
   * navigator box change. No lane is built again and no layout is read.
   */
  function flow(now: number) {
    const { start, end } = M.range(win, now);
    const least = M.minBar(end - start);
    for (const { n, lane } of flowLanes) paint(n, lane, start, end, now, flowTw, least, 0, false);
    drawSends(start, end, now, flowTw, least);
    drawAxis(start, end, flowTw, now);
    drawNav(now, flowStrip);
  }
  let flowing = 0;
  let lastFlow = 0;
  const frame = () => {
    flowing = 0;
    if (!shown) return;
    const now = Date.now();
    // With reduced motion, the window moves once a second.
    // A move of less than a quarter px does not show: it waits.
    if (win.follow && !dragging && !navAnim && flowLanes.length + lines.length && now - lastFlow >= (still() ? 1000 : win.len / flowTw / 4)) {
      lastFlow = now;
      traceStep("recorder.flow", () => flow(now));
    } else if (navAnim) drawNav(now);
    flowing = requestAnimationFrame(frame);
  };

  const axisLabels = new Map<number, HTMLElement>();
  let drawnAxis = { start: 0, end: 0, tw: 1, now: 0 };
  function drawAxis(start: number, end: number, tw: number, now: number, margin = 0) {
    drawnAxis = { start, end, tw, now };
    const step = M.tickStep(end - start);
    const span = end - start;
    const x = (ms: number) => ((ms - start) / span) * tw;
    const pad = (margin / tw) * span;
    const at = M.ticks(start - pad, end + pad, step, zoneOffset(start));
    const seenTicks = new Set<number>();
    const off = zoneOffset(start);
    const firstShown = at.find((ms) => x(ms) >= 0);
    for (const ms of at) {
      const px = x(ms);
      if (px < -margin || px > tw + margin) continue;
      seenTicks.add(ms);
      let el = axisLabels.get(ms);
      if (!el) {
        el = h("span", "rec-tick");
        axisLabels.set(ms, el);
        axisTrack.append(el);
      }
      // Days at a day step and at each midnight; the first tick of an hour step takes its date too.
      const kind = M.axisKind(ms, step, ms === firstShown, off);
      setText(el, kind === "date" ? shortDate(ms) : kind === "datetime" ? `${shortDate(ms)} ${axisTime(ms, step < 60000)}` : axisTime(ms, step < 60000));
      el.style.left = `${px}px`;
    }
    for (const [ms, el] of axisLabels) {
      if (seenTicks.has(ms)) continue;
      el.remove();
      axisLabels.delete(ms);
    }
    const nx = x(now);
    nowLine.style.display = nx >= 0 && nx <= tw ? "" : "none";
    nowLine.style.left = `${nameW() + nx}px`;
  }

  // ---- The log ----

  /**
   * Reads each Host's log in bounded windows, one read at a time: first the
   * window and one length before it, at the window's scale, then the rest of
   * the navigator's span at its scale. A range is read again when the window
   * is much finer than its merge, and all of it after the Host connects
   * again. A cut reply holds only its newest rows: the rest stays unread,
   * draws hatched, and is read next. Live changes come from the sessions, so
   * the open window needs no poll.
   */
  function readLogs(now: number) {
    const { start, end } = M.range(win, now);
    const minMs = Math.max(250, Math.floor((end - start) / timeW()));
    const nav = navSpan(now);
    // The navigator's scale: its span over about the lanes' width.
    const navMs = Math.max(minMs, Math.floor((nav.e - nav.s) / timeW()));
    for (const hst of hostsNow.values()) {
      if (!hst.up) continue;
      let c = logs.get(hst.key);
      if (!c || c.gen !== hst.gen) {
        if (c?.timer) clearTimeout(c.timer);
        if (c?.fresh) clearTimeout(c.fresh);
        // A new connection reads all again; the old rows show until the first read comes.
        c = { gen: hst.gen, pieces: [], log: c?.log ?? null, none: false, version: (c?.version ?? 0) + 1, pending: false, backoff: 0, retryAt: 0, timer: null, ledger: -1, freshAt: 0, fresh: null };
        logs.set(hst.key, c);
      }
      // The ledger changed, or the first read came: the tasks' history is read again, once the Host's log holds the change.
      const ledger = hst.within(() => ledgerGen);
      if (c.pieces.length && c.log?.changes_from != null && ledger !== c.ledger) {
        c.ledger = ledger;
        c.freshAt = now + HISTORY_WAIT;
        const entry = c;
        if (c.fresh) clearTimeout(c.fresh);
        c.fresh = setTimeout(() => {
          entry.fresh = null;
          if (logs.get(hst.key) === entry) draw(true);
        }, HISTORY_WAIT);
      }
      if (c.pending || now < c.retryAt) continue;
      if (c.none) continue;
      // After the first read, the time since its end is the live states the view saw.
      const last = c.pieces.reduce((m, p) => Math.max(m, p.to), 0);
      const top = c.pieces.length ? last : now;
      // The newest part first: what the window shows, then what the navigator shows.
      const nearSpan: [number, number] = [Math.max(reachStart, start - win.len), Math.min(end, top)];
      const navRange: [number, number] = [Math.max(reachStart, nav.s), Math.min(nav.e, top)];
      // Fetch a window ahead of a backward pan. Refill it only after half the buffer is used.
      const gap = M.unread(c.pieces, nearSpan[0], nearSpan[1], minMs).pop();
      const near = gap && gap[1] > start - win.len / 2 ? gap : undefined;
      // With no range to read, a waiting ledger change reads the newest part again: its tasks come with their history.
      const again = c.freshAt > 0 && now >= c.freshAt ? M.historyRead(c.pieces, now, minMs) : null;
      const want = near ?? M.unread(c.pieces, navRange[0], navRange[1], navMs).pop() ?? again;
      if (!want) continue;
      const history = want === again;
      if (history) c.freshAt = 0;
      const scale = near || history ? minMs : navMs;
      // What the read must lower, or it made no progress.
      const span = near ? nearSpan : navRange;
      const before = M.unreadLen(c.pieces, span[0], span[1], scale);
      // A range that ends at the newest read's end reads on to now.
      const [from, to] = [want[0], want[1] >= top ? now : want[1]];
      const ask = hst.within(() => hst.log(from, to, scale));
      if (!ask) {
        Object.assign(c, { none: true, version: c.version + 1 });
        continue;
      }
      const entry = c;
      entry.pending = true;
      ask.then((log) => {
        if (logs.get(hst.key) !== entry) return;
        entry.pending = false;
        const covered = M.coveredFrom(log, from, to);
        if (covered < to) {
          const piece = { from: covered, to, minMs: scale, log };
          entry.pieces = M.keepNear(M.addPiece(entry.pieces, piece), M.range(win, Date.now()), piece);
          entry.log = M.joinPieces(entry.pieces);
          entry.version++;
        }
        // A read that left the range as unread as before stops: the range stays hatched, and the next read waits.
        if (!history && M.unreadLen(entry.pieces, span[0], span[1], scale) >= before) backOff(hst, entry);
        else entry.backoff = 0;
        // A read follows a window move, the first show or a new connection: the lanes are exactly those that overlap the window.
        full = true;
        draw(true);
      }, () => {
        if (logs.get(hst.key) !== entry) return;
        // The range stays unread: the next read tries again after a wait.
        entry.pending = false;
        backOff(hst, entry);
      });
    }
  }

  /** A read failed or added nothing: the next waits, twice as long each time up to 10 min, and a draw comes then on its own. */
  function backOff(hst: RecHost, c: LogCache) {
    c.backoff = Math.min(MAX_BACKOFF, Math.max(FIRST_BACKOFF, c.backoff * 2));
    c.retryAt = Date.now() + c.backoff;
    if (c.timer) clearTimeout(c.timer);
    c.timer = setTimeout(() => {
      c.timer = null;
      if (logs.get(hst.key) === c) draw(true);
    }, c.backoff);
  }

  /** The ranges of the window a Host's reads do not hold yet, up to the newest read's end. After it, the live states. */
  function gapsOf(laneHost: string, a: number, b: number): [number, number][] {
    const c = logs.get(laneHost || (hostsNow.keys().next().value ?? ""));
    if (!c?.pieces.length) return [];
    const last = c.pieces.reduce((m, p) => Math.max(m, p.to), 0);
    return M.unread(c.pieces, a, Math.min(b, last));
  }

  // ---- The navigator ----

  /**
   * The navigator's strip: the range control sets its span (`span`) and the
   * arrows move it one step. The window lives inside it: a drag on the strip
   * never moves or scales the strip (`stripDrag`). A window moved from the
   * lanes or the keys takes the strip with it, and a window that grows past
   * the span takes the next span that holds it. `tail`: the strip ends at
   * now and goes with it.
   */
  let ctx: { s: number; e: number } | null = null;
  let span: number | null = null;
  let tail = true;
  let stripDrag = false;
  /** A span change in progress: the strip goes from `from` to its new place in `--motion-move`. */
  let navAnim: { from: { s: number; e: number }; t0: number; dur: number } | null = null;
  const reachAt = (now: number) => ({ s: reachStart, e: now + M.pad(win.len) });
  function navSpan(now: number) {
    if (stripDrag && ctx) return ctx;
    const r = M.range(win, now);
    const reach = reachAt(now);
    if (span === null) span = keptSpan() ?? M.navPick(r.end - r.start);
    const fits = M.navGrow(span, r.end - r.start);
    if (fits !== span) {
      span = fits;
      keepSpan(span);
    }
    ctx = M.navContext(ctx, r, tail, reach, span);
    tail = ctx.e >= Math.max(reach.e, r.end) - 1;
    return ctx;
  }
  /** The range control picked a span: the strip takes it around the window, and a longer window takes the strip's length. */
  function pickSpan(v: number) {
    if (v === span) return;
    const now = Date.now();
    const from = ctx;
    const r = M.range(win, now);
    const reach = reachAt(now);
    span = v;
    keepSpan(v);
    ctx = M.navContext(null, { start: Math.max(r.start, r.end - v), end: r.end }, tail, reach, v);
    tail = ctx.e >= Math.max(reach.e, r.end) - 1;
    win = M.navKeep(win, ctx, tail, now);
    if (from && !still()) navAnim = { from, t0: performance.now(), dur: Number(move().duration) };
    keepLen(win.len);
    moved();
  }
  /** An arrow of the range control: the strip goes one step, and the window stays inside it. */
  function stepSpan(dir: -1 | 1) {
    const now = Date.now();
    const reach = reachAt(now);
    const c = M.navShift(navSpan(now), dir, reach);
    ctx = c;
    tail = c.e >= reach.e - 1;
    win = M.navKeep(win, c, tail, now);
    keepLen(win.len);
    moved();
  }
  rangeBar.addEventListener("click", (e) => {
    const b = (e.target as HTMLElement).closest<HTMLButtonElement>(".rec-range-btn");
    if (!b || b.disabled) return;
    if (b === earlier) stepSpan(-1);
    else if (b === later) stepSpan(1);
    else pickSpan(Number(b.dataset.span));
    dom.focusBoard();
  });
  quietBtn.addEventListener("click", () => {
    showQuiet = !showQuiet;
    keepQuiet(showQuiet);
    moved();
    dom.focusBoard();
  });
  scroll.addEventListener("pointermove", (e) => {
    pointerY = e.clientY;
  });
  scroll.addEventListener("pointerleave", () => {
    pointerY = null;
  });
  /** The room at each end of the strip for an edge handle, and the least width of the window box, in px at zoom 1. */
  const NAV_ROOM = 14;
  const NAV_LEAST = 12;
  /** The navigator's scale for a strip `w` px wide. */
  function navMap(now: number, w: number) {
    const { s, e } = navSpan(now);
    return { s, e, ...M.navScale(s, e, w, NAV_ROOM * z(), NAV_ROOM * z()) };
  }
  /** The least px of a column and its gap, at zoom 1. */
  const COL_LEAST = 5;
  /** The part of the strip that the columns drew: each span change, data change or new slice draws them again. */
  let drawn: { s: number; e: number; k: number } | null = null;
  let colSig = "";
  const unreadEls: HTMLElement[] = [];
  /**
   * Counts and draws the columns for the strip `[s, e]` at `k` px a ms, with
   * one strip's length more at each side, so a drag that takes the strip with
   * it only moves them. Each column starts on a whole px.
   */
  function drawColumns(s: number, e: number, k: number, now: number) {
    const span = e - s;
    const step = M.sliceOf(span, span * k, COL_LEAST * z());
    const hgt = stripHeight;
    const sig = JSON.stringify([dataGen, step, Math.floor(s / step), Math.floor(e / step), Math.floor(now / step), (span * k).toFixed(1), Math.round(k * step * 1000), hgt, zoneOffset(s)]);
    if (sig === colSig) return;
    colSig = sig;
    // The slices start on the local hour or midnight.
    const off = zoneOffset(s) % step;
    const from = Math.floor((s - span + off) / step) * step - off;
    const n = Math.ceil((Math.min(e + span, now + step) - from) / step);
    const gaps = new Map<string, readonly [number, number][]>();
    for (const [key, hst] of hostsNow) if (hst.up) gaps.set(framed ? key : "", gapsOf(key, from, from + n * step));
    const fails: { lane: string; at: number }[] = [];
    for (const x of marks.values()) if (x.r.outcome === "failed" && x.mark.end !== null) fails.push({ lane: x.mark.lane, at: x.mark.end });
    const c = M.columnsOf(lanes, fails, from, step, n, now, gaps);
    drawn = { s, e, k };
    const x = (i: number) => Math.round((from + i * step - s) * k);
    // The tallest column in the strip leaves some room at the top. A few agents do not fill it.
    let most = 4;
    for (let i = 0; i < n; i++) if (from + (i + 1) * step > s && from + i * step < e) most = Math.max(most, c.work[i] + c.wait[i] + c.fail[i]);
    const unit = (hgt - 6 * z()) / most;
    const d = ["", "", ""];
    // Where one Host is not read yet, the strip has the hatch.
    const holes: [number, number][] = [];
    for (const [a, b] of [...gaps.values()].flat().sort((p, q) => p[0] - q[0])) {
      const [x0, x1] = [Math.round((a - s) * k), Math.round((b - s) * k)];
      const last = holes[holes.length - 1];
      if (last && x0 <= last[1]) last[1] = Math.max(last[1], x1);
      else if (x1 > x0) holes.push([x0, x1]);
    }
    for (let i = 0; i < n; i++) {
      const [x0, x1] = [x(i), x(i + 1)];
      let y = hgt;
      [c.work[i], c.wait[i], c.fail[i]].forEach((v, j) => {
        if (!v) return;
        // A wait and a failure stay at least 2 px high.
        const t = Math.max(j ? 2 : 1, Math.round(v * unit));
        y -= t;
        d[j] += `M${x0} ${y}h${x1 - x0 - 1}v${t}H${x0}z`;
      });
    }
    // A line at each midnight, in the 1px before the column that starts there.
    const nights = span > DAY ? M.ticks(s - span, Math.min(e + span, now), DAY, zoneOffset(s)) : [];
    colDay.setAttribute("d", nights.map((ms) => `M${Math.round((ms - s) * k) - 1} 0h1v${hgt}h-1z`).join(""));
    [colWork, colWait, colFail].forEach((p, j) => p.setAttribute("d", d[j]));
    pool(unreadEls, holes.length, colsTrack, "rec-strip-unread");
    holes.forEach(([a, b], i) => {
      unreadEls[i].style.left = `${a}px`;
      unreadEls[i].style.width = `${b - a}px`;
      setAttr(unreadEls[i], "title", t("recorder.unread"));
    });
  }

  /** The label's form: the dates and the times, the days or the times alone, the length alone. */
  type Form = "dates" | "times" | "short" | "len";
  let form: Form = "times";
  let labelSig = "";
  function windowText(f: Form, start: number, at: number, len: string): string {
    if (f === "len") return len;
    const stamp = f === "dates" ? dateTime : f === "short" && at - start >= DAY ? shortDate : clockTime;
    return t("recorder.window", { start: stamp(start), end: stamp(at), span: len });
  }
  /**
   * Picks the label's form for the row's width and gives it the room of its
   * longest text, so the strip keeps its width while the window moves. A strip
   * of a day or less that ends at now needs no dates: the axis has them.
   */
  function fitLabel(now: number) {
    navSpan(now);
    const plain = tail && span! <= DAY;
    const small = narrow();
    const sig = JSON.stringify([bar.clientWidth, z(), plain, small, quietCount, showQuiet, dateTime(0), t("recorder.window")]);
    if (sig === labelSig) return;
    labelSig = sig;
    const text = small ? tn("recorder.quietHost", quietCount) : tn(showQuiet ? "recorder.quietShown" : "recorder.quietHidden", quietCount);
    setText(quietBtn, text);
    const room = bar.clientWidth - rangeBar.offsetWidth - quietBtn.offsetWidth;
    const len = dur(DAY - MINUTE);
    const months = Array.from({ length: 12 }, (_, i) => Date.UTC(2026, i, 28, 22, 58));
    const wide = (f: Form) => Math.max(...(f === "len" ? [0] : months).map((ms) => textW(windowText(f, ms, ms + (f === "short" ? 2 * DAY : 0), len)))) + 28 * z();
    const forms: [Form, number][] = plain ? [["times", 280]] : [["dates", 480], ["short", 280]];
    const pick = small ? undefined : forms.find(([f, strip]) => room - wide(f) >= strip * z());
    form = pick?.[0] ?? "len";
    label.style.width = `${wide(form)}px`;
  }

  /** The range control and the quiet lanes' button. `s`: the strip's start. A drag changes none of them. */
  function drawButtons(s: number) {
    for (const b of spanBtns) {
      const v = Number(b.dataset.span);
      const text = v === DAY ? tn("recorder.dur.d", 1) : Number.isFinite(v) ? dur(v) : t("recorder.rangeAll");
      setText(b, text);
      setAttr(b, "aria-label", text);
      setAttr(b, "aria-pressed", String(v === span));
      b.classList.toggle("on", v === span);
    }
    const qText = tn(showQuiet ? "recorder.quietShown" : "recorder.quietHidden", quietCount);
    setAttr(quietBtn, "aria-label", qText);
    if (narrow()) setAttr(quietBtn, "title", qText);
    else if (quietBtn.title) quietBtn.removeAttribute("title");
    setAttr(quietBtn, "aria-pressed", String(showQuiet));
    quietBtn.disabled = !quietCount;
    quietBtn.classList.toggle("on", showQuiet && quietCount > 0);
    earlier.disabled = s <= reachStart + 1;
    later.disabled = tail;
  }

  /** The navigator at `now`. `width`: the strip's width when the caller knows it, so a drag reads no layout. */
  function drawNav(now: number, width?: number) {
    const w = width ?? (strip.clientWidth || 1);
    const to = navMap(now, w);
    let { s, e, x: px } = to;
    const inner = Math.max(1, w - 2 * NAV_ROOM * z());
    const a = navAnim;
    // The columns draw at `at`; one transform takes them to the strip's place on this frame.
    let at: { s: number; e: number } = to;
    if (a) {
      const p = (performance.now() - a.t0) / a.dur;
      if (!(p < 1) || dragging) navAnim = null;
      else {
        const q = 1 - (1 - p) ** 3;
        s = a.from.s + (to.s - a.from.s) * q;
        e = a.from.e + (to.e - a.from.e) * q;
        px = M.navScale(s, e, w, NAV_ROOM * z(), NAV_ROOM * z()).x;
        // Draw at the longer of the two spans, so the strip has columns to its ends all the way.
        if (a.from.e - a.from.s > to.e - to.s) at = a.from;
      }
    }
    // A drag moves the columns it has, until the strip leaves the part they cover.
    const held = dragging && drawn && s >= 2 * drawn.s - drawn.e && e <= 2 * drawn.e - drawn.s;
    if (!held) drawColumns(at.s, at.e, inner / (at.e - at.s), now);
    const base = drawn!;
    const k = inner / (e - s) / base.k;
    const dx = (base.s - s) * k * base.k;
    const same = Math.abs(k - 1) < 1e-3;
    const tf = same ? (Math.round(dx) ? `translateX(${Math.round(dx)}px)` : "") : `translateX(${dx}px) scaleX(${k})`;
    if (colsTrack.style.transform !== tf) colsTrack.style.transform = tf;
    if (!dragging) drawButtons(to.s);
    stripNow.style.left = `${px(now)}px`;
    const { start, end } = M.range(win, now);
    const least = NAV_LEAST * z();
    const bw = Math.max(least, px(end) - px(start));
    // A box held at its least width keeps its right end, so a following window stays on now.
    const bx = Math.min(px(start), px(end) - bw);
    box.style.left = `${bx}px`;
    box.style.width = `${bw}px`;
    const stop = win.follow ? now : win.at;
    // Across a midnight, the full words take the dates.
    const days = M.crossesDay(start, stop, zoneOffset(stop));
    const stamp = days ? dateTime : clockTime;
    const text = t("recorder.window", { start: stamp(start), end: stamp(stop), span: dur(win.len) });
    setText(label, windowText(form, start, stop, dur(win.len)));
    setAttr(label, "title", text);
    setAttr(box, "aria-valuetext", win.follow ? t("recorder.following", { window: text }) : text);
    setAttr(box, "aria-valuemin", String(Math.round(s / 1000)));
    setAttr(box, "aria-valuemax", String(Math.round(now / 1000)));
    setAttr(box, "aria-valuenow", String(Math.round(stop / 1000)));
  }

  /** A new window, chosen by the person: the set of lanes is worked out again, and its length is kept. */
  function setWin(next: M.Win) {
    win = next;
    keepLen(win.len);
    moved();
  }

  // ---- A live move: a drag on the strip or the lanes ----

  /**
   * While a drag runs, the lanes and the axis move by one transform from the
   * range drawn at its start (with room past both edges), and the set of
   * lanes stays. Past that room, or at more than twice or half the scale,
   * they draw once again and the transform starts from there.
   */
  let liveBase: { start: number; end: number; now: number; tw: number; nodes: LaneNode[]; pad: number } | null = null;
  let liveStrip = 1;
  /** Draws the range a drag moves from, and keeps the lanes on the screen: only they move with it. */
  function liveDraw(now: number, tw: number) {
    clearTransforms();
    drawLines(now, 2 * tw);
    const top = scroll.scrollTop;
    const foot = top + (scroll.clientHeight || 800);
    const on = lines.flatMap((l, i) => (tops[i] + heights[i] >= top && tops[i] <= foot ? [nodes.get(l.key)!] : []));
    liveBase = { ...M.range(win, now), now, tw, nodes: on.filter((n) => n.blocks.length || n.segs.length || n.history), pad: PAD * z() };
  }
  function liveBegin(now: number) {
    readViewport();
    liveDraw(now, timeW());
    root.classList.add("dragging");
    dragging = true;
    liveStrip = strip.clientWidth || 1;
  }
  function clearTransforms() {
    for (const n of nodes.values()) {
      n.track.style.transform = "";
      for (const w of n.words) {
        if (w.move) w.el.style.translate = w.move = "";
        if (w.un) w.el.style.scale = w.un = "";
      }
    }
    axisTrack.style.transform = "";
    sendsEl.style.transform = "";
    for (const el of axisTrack.children) (el as HTMLElement).style.scale = "";
    nowLine.style.translate = "";
  }
  function liveShow() {
    const b = liveBase;
    if (!b) return;
    const { now, tw } = b;
    let to = M.range(win, now);
    let k = (b.end - b.start) / (to.end - to.start);
    let dx = ((b.start - to.start) / (to.end - to.start)) * tw;
    if (Math.abs(dx) > 1.5 * tw || k < 0.5 || k > 2) {
      liveDraw(now, tw);
      to = M.range(win, now);
      k = 1;
      dx = 0;
    }
    // The old range to the new: x' = k·x + dx, on each drawn track and the axis. The words keep their width.
    const base = liveBase!;
    const nowAt = (r: { start: number; end: number }) => ((now - r.start) / (r.end - r.start)) * tw;
    const tf = `translateX(${dx}px) scaleX(${k})`;
    const un = k === 1 ? "" : `${1 / k} 1`;
    // The window's start in the drawn px: the words of a block that runs past it stay in view.
    const view = -dx / k;
    for (const n of base.nodes) {
      n.track.style.transform = tf;
      for (const w of n.words) {
        const by = Math.round(wordsAt(w, view, k, base.pad) - w.x);
        const move = by ? `${by}px 0` : "";
        if (move !== w.move) w.el.style.translate = w.move = move;
        if (un !== w.un) w.el.style.scale = w.un = un;
      }
    }
    axisTrack.style.transform = tf;
    sendsEl.style.transform = tf;
    for (const el of axisTrack.children) (el as HTMLElement).style.scale = un;
    nowLine.style.translate = `${nowAt(to) - nowAt(base)}px 0`;
    drawNav(now, liveStrip);
  }
  /** The drag ends: the set of lanes is worked out again, and the length is kept. */
  function liveEnd() {
    liveBase = null;
    stripDrag = false;
    dragging = false;
    root.classList.remove("dragging");
    clearTransforms();
    keepLen(win.len);
    moved();
  }

  /**
   * The pointer on the strip. Drag the box (or the strip) to move the window;
   * drag a handle to move that end. The strip holds still: the window goes
   * with the pointer and stops at the strip's ends. A click outside the box
   * centers the window there.
   */
  strip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    readViewport();
    const now = Date.now();
    const w = strip.clientWidth || 1;
    const rect = strip.getBoundingClientRect();
    const target = e.target as HTMLElement;
    const handle = target.closest(".rec-handle");
    const onBox = target.closest(".rec-box");
    const part = handle ? (handle.classList.contains("l") ? "l" : "r") : "box";
    const x0 = e.clientX;
    const c = navSpan(now);
    const atEnd = tail;
    const win0 = win;
    const perPx = (c.e - c.s) / Math.max(1, w - 2 * NAV_ROOM * z());
    let moved_ = false;
    strip.setPointerCapture(e.pointerId);
    const move_ = (ev: PointerEvent) => {
      if (!moved_ && Math.abs(ev.clientX - x0) < 3) return;
      if (!moved_) {
        liveBegin(now);
        stripDrag = true;
      }
      moved_ = true;
      win = M.navDrag(win0, part, (ev.clientX - x0) * perPx, c, atEnd, now);
      liveShow();
    };
    const up = (ev: PointerEvent) => {
      strip.removeEventListener("pointermove", move_);
      strip.removeEventListener("pointerup", up);
      strip.removeEventListener("pointercancel", up);
      if (moved_) return liveEnd();
      if (!onBox && ev.type === "pointerup") {
        // A click outside the box: the window centers there, with the same length, inside the strip.
        const r = M.range(win, now);
        const t0 = navMap(now, w).ms(x0 - rect.left);
        win = M.navDrag(win, "box", t0 - (r.start + r.end) / 2, c, atEnd, now);
        keepLen(win.len);
        moved();
      }
    };
    strip.addEventListener("pointermove", move_);
    strip.addEventListener("pointerup", up);
    strip.addEventListener("pointercancel", up);
  });

  // ---- Lanes: drag to move the window; Ctrl+wheel zooms at the pointer; Shift+wheel moves it ----

  /** A drag on the lanes just ended: the click it makes does not select. */
  let dragClick = false;
  body.addEventListener("pointerdown", (e) => {
    dragClick = false;
    if (e.button !== 0 || !(e.target as HTMLElement).closest(".rec-time")) return;
    const now = Date.now();
    const x0 = e.clientX;
    const y0 = e.clientY;
    let last = x0;
    let on = false;
    const move_ = (ev: PointerEvent) => {
      if (!on) {
        if (!M.laneDrag(ev.clientX - x0, ev.clientY - y0)) return;
        on = true;
        body.setPointerCapture(ev.pointerId);
        liveBegin(now);
        last = x0;
      }
      const d = ev.clientX - last;
      last = ev.clientX;
      win = M.panPx(win, d, liveBase?.tw ?? timeW(), now, reachStart, true);
      liveShow();
    };
    const up = () => {
      body.removeEventListener("pointermove", move_);
      body.removeEventListener("pointerup", up);
      body.removeEventListener("pointercancel", up);
      if (!on) return;
      dragClick = true;
      liveEnd();
    };
    body.addEventListener("pointermove", move_);
    body.addEventListener("pointerup", up);
    body.addEventListener("pointercancel", up);
  });
  // The click that ends a drag selects nothing.
  body.addEventListener("click", (e) => {
    if (!dragClick) return;
    dragClick = false;
    e.stopImmediatePropagation();
  }, true);

  /** Wheel moves: applied to the window at once, drawn once a frame. */
  let wheelFrame = 0;
  function wheelTo(next: M.Win) {
    win = next;
    if (wheelFrame) return;
    wheelFrame = requestAnimationFrame(() => traceStep("recorder.wheel", () => {
      wheelFrame = 0;
      keepLen(win.len);
      moved();
    }));
  }
  scroll.addEventListener("wheel", (e) => {
    const zoom = e.ctrlKey || e.metaKey;
    const side = e.shiftKey ? e.deltaY || e.deltaX : Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : 0;
    // A plain wheel scrolls the lanes up and down.
    if (!zoom && !side) return;
    e.preventDefault();
    if (dragging) return;
    traceStep("recorder.wheel.input", () => {
      readViewport();
      const now = Date.now();
      const tw = timeW();
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? tw : 1;
      if (zoom) {
        const r = M.range(win, now);
        const px = e.clientX - scroll.getBoundingClientRect().left - nameW();
        wheelTo(M.zoomAt(win, Math.exp(e.deltaY * unit * 0.0015), r.start + (px / tw) * (r.end - r.start), now, reachStart));
      } else wheelTo(M.panPx(win, side * unit, tw, now, reachStart, false));
    });
  }, { passive: false });

  // ---- Lanes: the pointer ----

  let scrollFrame = 0;
  function scrolled() {
    scrollFrame = 0;
    if (!shown) return;
    if (liveBase) return liveDraw(liveBase.now, liveBase.tw);
    const height = scroll.clientHeight || 800;
    if (height !== drawnHeight || scroll.clientWidth !== drawnWidth || appZoom() !== drawnZoom) return draw(true);
    if (!lines.length) return;

    const refillAt = rowBuffer(height) / 2;
    const top = scroll.scrollTop;
    if (lastDrawn < firstDrawn ||
        (firstDrawn > 0 && top - tops[firstDrawn] < refillAt) ||
        (lastDrawn < lines.length - 1 && tops[lastDrawn] + heights[lastDrawn] - (top + height) < refillAt)) {
      const { start, end, tw, now } = drawnAxis;
      traceStep("recorder.draw", () => paintRows(start, end, now, tw, 0, top, true));
    }
  }
  scroll.addEventListener("scroll", () => {
    if (!scrollFrame) scrollFrame = requestAnimationFrame(() => traceStep("recorder.scroll", scrolled));
  });
  // The sweep waits while the pointer is over the lanes.
  body.addEventListener("pointerenter", () => (hover = true));
  body.addEventListener("pointerleave", () => (hover = false));
  body.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    // A block opens its result, as its icon does. With no result, it does its Ledger row's click.
    const chip = target.closest<HTMLElement>(".rec-result");
    const task = target.closest<HTMLElement>(".rec-task");
    const x = task?.dataset.key ? marks.get(task.dataset.key) : undefined;
    if (x) {
      e.stopPropagation();
      dom.focusBoard();
      lightKey(x.mark.key, false);
      if (chip || opensResult(x)) runTarget(x, { result: x.r }, false);
      else act(false);
      return;
    }
    const el = target.closest<HTMLElement>(".rec-line");
    if (!el?.dataset.key) return;
    const l = lines.find((x) => x.key === el.dataset.key);
    if (!l || l.kind === "host") return;
    dom.focusBoard();
    lightKey(l.key, false);
    act(false);
  });

  // ---- The light and the acts ----

  function lightKey(key: string | null, scrollTo = true) {
    readViewport();
    lit = key;
    const m = key ? marks.get(key) : undefined;
    litLane = m ? m.mark.lane : null;
    const laneKey = m ? m.mark.lane : key;
    const i = lines.findIndex((l) => l.key === laneKey);
    if (i >= 0 && scrollTo) {
      const top = scroll.scrollTop;
      const vh = scroll.clientHeight - (head.offsetHeight || 0);
      if (tops[i] < top) scroll.scrollTop = tops[i];
      else if (tops[i] + heights[i] > top + vh) scroll.scrollTop = tops[i] + heights[i] - vh;
    }
    drawLines(Date.now());
  }

  /**
   * The stops, in order: each lane, and after it its blocks in the window,
   * in send order. A Host block's head is not a stop.
   */
  function stops(now: number): string[] {
    const { start, end } = M.range(win, now);
    const out: string[] = [];
    for (const l of lines) {
      if (l.kind === "host") continue;
      out.push(l.key);
      for (const m of marksByLane.get(l.key) ?? []) if (m.start <= end && (m.end ?? now) >= start) out.push(m.key);
    }
    return out;
  }

  /** Lights the stop above or below. */
  function step(dir: 1 | -1) {
    const list = stops(Date.now());
    if (!list.length) return;
    const i = list.indexOf(lit ?? "");
    const n = i < 0 ? (dir > 0 ? 0 : list.length - 1) : Math.min(list.length - 1, Math.max(0, i + dir));
    lightKey(list[n]);
  }

  /** Runs a block's target in its Host: the pane (maximized with `max`), the owning Skipper, or the result. */
  function runTarget(x: MarkInfo, tg: Target, max: boolean) {
    const hst = hostsNow.get(x.hst);
    if (!hst?.up) return;
    if (framed) hst.focus();
    if ("result" in tg) {
      closeMission();
      openLedgerResult(tg.result.uid, titleOf(tg.result), tg.result.hostId);
      return;
    }
    closeMission("pane" in tg ? tg.pane.id : tg.skipper.id, max);
  }

  /**
   * A block's act, as its Ledger row: Enter its click, Shift+Enter (`alt`)
   * its icon, the maximize key whichever of the two is the pane. From the
   * row and the sessions now.
   */
  function actMark(x: MarkInfo, alt: boolean, max: boolean) {
    const hst = hostsNow.get(x.hst);
    if (!hst?.up) return;
    const tg = hst.within(() => {
      const r = ledgerRows().find((e) => e.uid === x.r.uid) ?? x.r;
      return taskTargets(taskLook(r), finished(r));
    });
    if (!tg) return;
    const pick = max ? [tg.click, tg.icon].find((c) => c && !("result" in c)) ?? null : alt ? tg.icon : tg.click;
    if (pick) runTarget(x, pick, max);
  }

  /** On a lane: goes to its session when it runs. On a block: its row's act. `max`: maximized. `alt`: Shift+Enter. */
  function act(max: boolean, alt = false) {
    const x = lit ? marks.get(lit) : undefined;
    if (x) return actMark(x, alt, max);
    const l = lines.find((y) => y.key === lit);
    if (!l || l.kind === "host") return;
    const s = l.lane.live;
    if (!s || s.state === "done") return;
    const hst = framed ? hostsNow.get(l.lane.host) : undefined;
    if (hst && !hst.up) return;
    if (hst) hst.focus();
    closeMission(s.id, max);
  }

  /** The next lane that waits now, the oldest wait first. */
  function nextWaiting() {
    const waits = lines.flatMap((l) => (l.kind === "lane" && l.lane.live?.state === "waiting" ? [l.lane] : []))
      .sort((a, b) => (M.stateNow(a)?.at ?? 0) - (M.stateNow(b)?.at ?? 0));
    if (!waits.length) return;
    const i = waits.findIndex((l) => l.key === lit);
    lightKey(waits[(i + 1) % waits.length].key);
  }

  /** Runs a board command on the Recorder. `false`: not the Recorder's command. */
  function runCommand(cmd: BoardCommand): boolean {
    const now = Date.now();
    const len = win.len;
    switch (cmd) {
      case "up": step(-1); return true;
      case "down": step(1); return true;
      case "left": setWin(M.pan(win, -len / 10, now, reachStart)); return true;
      case "right": setWin(M.pan(win, len / 10, now, reachStart)); return true;
      case "page-back": setWin(M.pan(win, -len, now, reachStart)); return true;
      case "page-fwd": setWin(M.pan(win, len, now, reachStart)); return true;
      case "zoom-in": setWin(M.zoom(win, 1 / 1.25, now, reachStart)); return true;
      case "zoom-out": setWin(M.zoom(win, 1.25, now, reachStart)); return true;
      case "fit": setWin(M.settle({ len, at: reachStart + len, follow: false }, now, reachStart)); return true;
      // End: to now, following, with the same length.
      case "end": setWin(M.live(win, now, reachStart)); return true;
      case "go": act(false); return true;
      case "go-alt": act(false, true); return true;
      case "go-max": act(true); return true;
      case "next-waiting": nextWaiting(); return true;
      // The panel and the board menu belong to Crew.
      case "panel":
      case "menu": return true;
      default: return false;
    }
  }

  return {
    root,
    draw,
    run: runCommand,
    /** Shows the Recorder, following. `focus`: the session to light. */
    show(focus: string | null) {
      shown = true;
      ctx = null;
      span = null;
      tail = true;
      navAnim = null;
      root.hidden = false;
      win = M.lastN(keptLen(), Date.now(), reachStart);
      if (!flowing) flowing = requestAnimationFrame(frame);
      dataSig = "";
      full = true;
      draw(true);
      if (focus) {
        const l = lines.find((x) => x.kind === "lane" && (x.lane.live?.id === focus || x.lane.id === focus));
        if (l) lightKey(l.key);
      }
      const firstLane = lines.find((l) => l.kind !== "host");
      if (!lit && firstLane) lightKey(firstLane.key);
    },
    hide() {
      shown = false;
      root.hidden = true;
      cancelAnimationFrame(scrollFrame);
      scrollFrame = 0;
      cancelAnimationFrame(flowing);
      flowing = 0;
    },
    /** The board closed: the light, the lines and what the view saw go. The logs are read again on the next open. */
    reset() {
      lit = null;
      litLane = null;
      marks.clear();
      marksByLane = new Map();
      flowLanes = [];
      for (const n of nodes.values()) n.el.remove();
      nodes.clear();
      lines = [];
      set = new Set();
      dataSig = "";
      seen.clear();
      held.clear();
      for (const c of logs.values()) if (c.timer) clearTimeout(c.timer);
      logs.clear();
      opened = Date.now();
    },
  };
}
