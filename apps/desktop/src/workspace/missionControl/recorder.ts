/**
 * The Recorder (#306): Mission control's second view. One lane for each
 * session on a time axis, with the session's states over time: Admiral, each
 * Skipper scope (a restarted Skipper keeps its lane) and each worker agent
 * session, one block per Host, in the tree's order. The states come from
 * the Host's session state log (`session_log@1`) and from the live sessions,
 * so past waits show at their true length. A Host without the log shows its
 * live sessions from the time the view opened. recorderModel.ts does the sums.
 *
 * One view, with no presets and no filters. The name column stays in place;
 * the timeline shows the window. The navigator at the foot shows the whole
 * reach, the session log's retention, with the window as a box: drag the
 * box to go back, drag an edge to widen or narrow it. A window that ends at
 * now follows at a fixed scale. The window's length is kept for the next
 * open.
 *
 * The set of lanes changes only when the person moves the window, when a
 * session starts (its lane appends at the end of its group) and in the
 * once-a-minute sweep while the window follows. Lanes keep their node by
 * key, and draw only in the scroll view plus one screen above and below.
 * Nothing folds. A window change is instant.
 *
 * Needs you and Results sit in a column at the right of the lanes, above
 * the navigator, from the same rows and model as the Ledger. Tab and
 * Shift+Tab step the keys through the lanes, the column and the navigator.
 *
 * Tasks come from the Ledger's rows and model (`taskLook`, `taskTargets`). A
 * task is a bracket under its worker's bar, from its send to its end, with a
 * send tick from its owner's lane; a hand-off is a bracket on its target
 * Skipper's lane. Enter and Shift+Enter on a lit bracket do what the Ledger
 * row's click and icon do.
 */
import type { SessionInfo } from "../../platform/types";
import { agentIcon, agentKind, agentProgram, programIcon } from "../../appearance/agentIcon";
import { skiffAgentName, skipperWord } from "../../app/skiffAgent";
import { S, sessions } from "../../app/state";
import { h, setAttr, setText } from "../../ui/dom";
import { move, still } from "../../ui/motion";
import { t, tn } from "../../i18n";
import { axisTime, clockTime, dateTime, daysAgo, zoneOffset } from "../../i18n/time";
import { generation as ledgerGen, ledgerRows, titleOf, type Entry } from "../ledgerStore";
import { NEED, needWord, sections, taskLook, taskTargets, units, type Look, type Target } from "../ledgerModel";
import { openLedgerResult } from "../../terminal/peek";
import { fuzzy, locate, scopeName, taskTitle } from "../model";
import { skipperFace } from "../skipperFace";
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
  /** Reads its session log for `[from, to]`. `null`: the Host has no log. */
  log(from: number, to: number, minMs: number): Promise<M.SessionLog> | null;
}

/** A Host's log as read: the range, the scale, and when. */
interface LogCache {
  gen: number;
  from: number;
  minMs: number;
  asOf: number;
  log: M.SessionLog | null;
  pending: boolean;
  /** A failed read waits before the next. */
  failedAt: number;
}

const DAY = 24 * 3600_000;
/** Where the window's length is kept between opens. */
const LEN_KEY = "skiff.recorder.len";
/** The kept length, else about the last hour. */
function keptLen(): number {
  const v = Number(localStorage.getItem(LEN_KEY));
  return Number.isFinite(v) && v >= M.MIN_LEN ? v : M.OPEN_LEN;
}
const keepLen = (len: number) => localStorage.setItem(LEN_KEY, String(Math.round(len)));
/** The sweep runs at most once a minute. */
const SWEEP = 60_000;
const MSG_MAX = 120;

type Line = { kind: "host"; key: string; host: string } | { kind: "lane"; key: string; lane: M.Lane };

/** A bracket's row as the Ledger sees it, and its Host. */
interface MarkInfo {
  mark: M.TaskMark;
  /** The RecHost's key. */
  hst: string;
  r: Entry;
  look: Look;
  planTitle: string | null;
  /** A hand-off's tasks: reported, and in all. */
  reported: { count: number; total: number } | null;
}

/** A row of Needs you or Results. `hst`: the RecHost's key. `light`: the lane or bracket it lights. */
interface SideRow {
  key: string;
  kind: "need" | "wait" | "result";
  hst: string;
  light: string | null;
  /** The task's row and look; none on a lane that waits. */
  r?: Entry;
  look?: Look;
  /** The lane that waits, on a "wait" row; the task's lane on a "need" row. */
  lane?: M.Lane;
  since?: number | null;
}

/** The result icon, as on a Ledger row. */
const RESULT_ICON = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M2 .65h4L8.35 3v6.35H2z"/><path d="M5.8.65V3.2h2.55"/></svg>';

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
  const foot = h("div", "rec-foot");
  const footName = h("div", "rec-foot-name");
  const label = h("div", "rec-window");
  footName.append(label);
  const strip = h("div", "rec-strip");
  const stripTicks = h("div", "rec-strip-ticks");
  const stripNow = h("div", "rec-strip-now");
  const box = h("div", "rec-box");
  box.tabIndex = 0;
  box.setAttribute("role", "slider");
  box.setAttribute("aria-label", t("recorder.navAria"));
  box.append(h("span", "rec-handle l"), h("span", "rec-handle r"));
  strip.append(stripTicks, stripNow, box);
  foot.append(footName, strip);
  // Needs you and Results: a column at the right of the lanes, above the navigator.
  const side = h("div", "rec-side");
  side.tabIndex = -1;
  const needsHead = h("div", "rec-side-head");
  const needsList = h("div", "rec-side-list rec-needs");
  const resultsHead = h("div", "rec-side-head");
  const resultsList = h("div", "rec-side-list rec-results");
  needsList.setAttribute("role", "list");
  resultsList.setAttribute("role", "list");
  needsList.setAttribute("aria-label", t("skippers.wordNeeds"));
  resultsList.setAttribute("aria-label", t("recorder.results"));
  side.append(needsHead, needsList, resultsHead, resultsList);
  const upper = h("div", "rec-upper");
  upper.append(scroll, side);
  main.append(upper, foot);
  root.append(main);
  parent.append(root);

  // ---- State ----

  let win: M.Win = { len: keptLen(), at: Date.now(), follow: true };
  /** Every lane the data can show, in Host order, then the tree's order. */
  let lanes: M.Lane[] = [];
  /** The lanes that show: the set changes only at a window move, a session start and the sweep. */
  let set = new Set<string>();
  let lines: Line[] = [];
  let thin = false;
  let lastRoom = -1;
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
  /** The lit lane, or the lit bracket's key. */
  let lit: string | null = null;
  /** The lit bracket's lane, so the light falls back to it when the row goes. */
  let litLane: string | null = null;
  let dataSig = "";
  let lastTimeDraw = 0;
  let lastSweep = 0;
  /** The next rebuild works the lane set out again, not only adds to it. */
  let full = true;
  let dragging = false;
  let hover = false;
  let shown = false;
  /** Needs you and Results, and the column's lit row. */
  let needRows: SideRow[] = [];
  let resultRows: SideRow[] = [];
  let sideLit: string | null = null;
  let sideSig = "";
  /** The brackets, by key, and by the lane they draw on, in send order. */
  const marks = new Map<string, MarkInfo>();
  let marksByLane = new Map<string, M.TaskMark[]>();
  type LaneNode = { el: HTMLElement; sig: string; track: HTMLElement; segs: HTMLElement[]; labels: HTMLElement[]; marks: HTMLElement[]; tasks: HTMLElement[]; tlabels: HTMLElement[] };
  const nodes = new Map<string, LaneNode>();
  let matched: Set<string> | null = null;

  const z = () => appZoom();
  const narrow = () => root.clientWidth > 0 && root.clientWidth < 600 * z();
  const nameW = () => (narrow() ? 72 : 320) * z();
  const timeW = () => Math.max(1, scroll.clientWidth - nameW());

  // ---- Words ----

  function dur(ms: number): string {
    const d = M.durParts(ms);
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

  /** A bracket's words after its title: the need word now, the outcome, and the chips that are words. Each from its field. */
  function markWords(x: MarkInfo): [string, string][] {
    const { r, look } = x;
    const out: [string, string][] = [];
    const need = !finished(r) && r.state !== "done" ? needWord(look.st) : null;
    if (need) out.push(["rec-w", need]);
    if (r.outcome === "failed") out.push(["rec-w f", t("recorder.failed")]);
    else if (r.outcome === "interrupted") out.push(["rec-w", t("recorder.interrupted")]);
    else if (r.outcome === "unobserved") out.push(["rec-w", t("recorder.unobserved")]);
    if (r.gone_at && !need) out.push(["rec-w", t("ledger.needGone")]);
    if (!r.result_exists && r.flushed_at) out.push(["rec-w", t("ledger.resultFlushed")]);
    if (r.elsewhere) out.push(["rec-w", t("ledger.elsewhere")]);
    if (x.reported) out.push(["rec-w", t("recorder.reportedOf", x.reported)]);
    else if (r.kind === "handoff" && r.reported_at) out.push(["rec-w", t("recorder.reported")]);
    return out;
  }

  /** The words before them: "sent ×N", the plan's title on its first task, then the title. */
  function markLead(x: MarkInfo): string[] {
    const n = x.r.sends ?? 0;
    return [...(n > 1 ? [t("recorder.sentAgain", { count: n })] : []), ...(x.planTitle ? [x.planTitle] : []), titleOf(x.r)];
  }

  /** A bracket's accessible name and title: the title, the state, its start and end, the outcome, the commit, the sender. */
  function markSaid(x: MarkInfo, now: number): string[] {
    const { mark: m, look, r } = x;
    const state = m.pending ? t("recorder.pending") : needWord(look.st) && !finished(r) && r.state !== "done" ? needWord(look.st)! : m.end !== null ? t("state.done") : t("state.working");
    const span = t("recorder.span", { start: clockTime(m.start), end: clockTime(m.end ?? now) });
    const words = markWords(x).map(([, w]) => w).filter((w) => w !== state);
    return [...markLead(x), state, span, ...words, ...(r.commit_ref ? [r.commit_ref] : []), senderName(r.owner)];
  }

  /** A task's label after its bracket: the lead, the words, the commit chip and the result chip. Built again only when it changes. */
  function taskLabel(el: HTMLElement, x: MarkInfo) {
    const words = markWords(x);
    const lead = markLead(x);
    const commit = x.r.commit_ref ?? null;
    const sig = JSON.stringify([lead, words, commit, x.r.result_exists, x.mark.key]);
    if (el.dataset.sig === sig) return;
    el.dataset.sig = sig;
    const parts: HTMLElement[] = [h("span", "rec-w t", lead.join(" · ")), ...words.map(([cls, w]) => h("span", cls, w))];
    if (commit) {
      const c = h("span", "rec-commit", commit.slice(0, 7));
      c.title = commit;
      parts.push(c);
    }
    if (x.r.result_exists) {
      const b = h("button", "rec-result");
      b.type = "button";
      b.tabIndex = -1;
      b.innerHTML = RESULT_ICON;
      b.title = t("ledger.openResult");
      b.setAttribute("aria-label", t("ledger.openResult"));
      b.dataset.key = x.mark.key;
      parts.push(b);
    }
    el.replaceChildren(...parts);
  }

  /** A worker's name: the pane name while it runs, else the log's, else its agent. */
  const workerName = (l: M.Lane) => (l.live ? taskTitle(l.live) : l.name || l.agent || (l.id ?? "").slice(0, 8));
  const laneName = (l: M.Lane) => (l.kind === "worker" ? workerName(l) : l.kind === "other" ? t("recorder.other") : l.name);

  // ---- Sessions: what the view sees ----

  /** The agent exited and the shell runs in front. */
  const shellNow = (s: SessionInfo) => agentKind(s) === "shell" && (s.agent_exit != null || !!s.was);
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
      M.track(sn, key, M.livePoint(s, now, shellNow(s)));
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
    const per = dom.hosts().map((hst) => [hst.key, hst.up, hst.gen, logs.get(hst.key)?.asOf ?? 0, hst.up && hst.within(() => {
      const ss = [...sessions.values()].map((s) => [s.id, s.state, s.started_at, s.name, s.title, s.label, s.foreground_program, s.waiting_cause, s.program_status?.kind, s.program_status?.msg, s.program_status?.stalled, s.skipper, s.coordinator, s.agent_exit, s.was?.agent, s.cwd]);
      return [ss, ledgerRows().length, ledgerGen, S.projects.map((p) => [p.name, p.fleet])];
    })]);
    // The zoom and the width change the grid: a change lays it out again.
    return JSON.stringify([per, search.value, z(), root.clientWidth, scroll.clientHeight]);
  }

  /** The Host's task and hand-off rows as the model places them. A schedule's run has no bracket. */
  function taskIns(rows: readonly Entry[]): M.TaskIn[] {
    const byUid = new Map(rows.map((r) => [r.uid, r]));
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
      });
    }
    return out;
  }

  function rebuild(now: number) {
    const hosts = dom.hosts();
    hostsNow = new Map(hosts.map((x) => [x.key, x]));
    framed = hosts.length > 1 || (hosts.length === 1 && !hosts[0].up);
    const all: M.Lane[] = [];
    marks.clear();
    const starts: number[] = [];
    const days: (number | undefined)[] = [];
    const needTasks: M.NeedTask[] = [];
    const needInfo = new Map<string, SideRow>();
    const results: (M.ResultIn & { row: SideRow })[] = [];
    for (const hst of hosts) {
      if (!hst.up) continue;
      const key = framed ? hst.key : "";
      const block = hst.within(() => {
        observe(hst, now);
        const rows = ledgerRows();
        for (const r of rows) {
          const at = Date.parse(r.sent_at);
          if (Number.isNaN(at)) continue;
          starts.push(at);
        }
        const c = logs.get(hst.key);
        days.push(c?.log?.log_days ?? undefined);
        const hd = held.get(hst.key)!;
        const live = [...sessions.values()].filter((s) => !s.peek);
        const liveKeys = new Set(live.map((s) => M.runKey(s.id, s.started_at)));
        const tasks = taskIns(rows);
        const ls = M.buildLanes({
          host: key, log: c?.log ?? null, asOf: c?.asOf ?? 0, live, gone: [...hd].filter(([k]) => !liveKeys.has(k)).map(([, s]) => s),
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
          marks.set(m.key, { mark: m, hst: hst.key, r, look: taskLook(r), planTitle: m.planFirst && plan ? titleOf(plan) : null, reported });
        }
        // Needs you: the tasks in NEED, as the Ledger counts them (work not closed), at their place in the Ledger's list.
        const order = new Map<string, number>();
        const sec = sections(units(null));
        for (const u of [...sec.working, ...sec.open]) for (const l of u.kids ?? (u.look ? [u.look] : [])) for (const k of [l, ...(l.kids ?? [])]) if (!order.has(k.r.uid)) order.set(k.r.uid, order.size);
        for (const r of rows) {
          if (r.kind === "plan" || r.schedule) continue;
          const mk = M.markKey(key, r.uid);
          const lane = marks.has(mk) ? ls.find((l) => l.key === marks.get(mk)!.mark.lane) ?? null : null;
          if (r.bucket !== "finished") {
            const look = taskLook(r);
            if (NEED[look.st]) {
              const since = M.needSince(look.st, lane, r, now);
              needTasks.push({ key: `need:${mk}`, host: key, id: r.id, order: order.get(r.uid) ?? null, lane: lane?.key ?? null, since });
              needInfo.set(`need:${mk}`, { key: `need:${mk}`, kind: "need", hst: hst.key, light: marks.has(mk) ? mk : lane?.key ?? null, r, look, lane: lane ?? undefined, since });
            }
          }
          results.push({ key: `res:${mk}`, id: r.id, kind: r.kind, state: r.state, result_exists: r.result_exists, updated_at: r.updated_at, row: { key: `res:${mk}`, kind: "result", hst: hst.key, light: marks.has(mk) ? mk : lane?.key ?? null, r, look: taskLook(r) } });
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
        starts.push(r.start);
      }
    }
    reachStart = M.reachOf(days, now, Math.min(now, ...starts));
    const blockOf = (hk: string) => (framed ? hk : "");
    const hstOf = new Map(hosts.map((x) => [blockOf(x.key), x.key]));
    needRows = M.needsList(needTasks, all, hosts.map((x) => blockOf(x.key))).map((n) => {
      if (n.kind === "task") return needInfo.get(n.key)!;
      const lane = all.find((l) => l.key === n.lane)!;
      return { key: n.key, kind: "wait", hst: hstOf.get(n.host) ?? "", light: lane.key, lane, since: n.since };
    });
    resultRows = M.resultsList(results).map((x) => x.row);
    if (sideLit && ![...needRows, ...resultRows].some((x) => x.key === sideLit)) sideLit = null;
  }

  /** The set of lanes for the window now: worked out again, or with the lanes that joined. Lays the lines out when it changed. */
  function updateSet(now: number) {
    const { start, end } = M.range(win, now);
    const known = new Set(lanes.map((l) => l.key));
    const next = full ? M.laneSet(lanes, start, end, now) : M.joinSet(new Set([...set].filter((k) => known.has(k))), lanes, start, end, now);
    if (full) lastSweep = now;
    full = false;
    applySet(next);
  }

  function linesFor(next: Set<string>): Line[] {
    const out: Line[] = [];
    const shownLanes = M.shownLanes(lanes, next);
    for (const hst of hostsNow.values()) {
      const key = framed ? hst.key : "";
      const own = shownLanes.filter((l) => l.host === key);
      // A Host shows its head when one of its lanes shows, or while it is not up.
      if (framed && (own.length || !hst.up)) out.push({ kind: "host", key: `host:${hst.key}`, host: hst.key });
      for (const l of own) out.push({ kind: "lane", key: l.key, lane: l });
    }
    return out;
  }

  /**
   * Shows a new set of lanes. The lanes on screen stay where they are (the
   * scroll anchor), the lanes under one that enters or leaves move in one
   * move, the lit lane passes its light on when it leaves, and the workers go
   * thin or back.
   */
  function applySet(next: Set<string>) {
    const before = lines;
    const oldTops = new Map(before.map((l, i) => [l.key, tops[i] ?? 0]));
    const top0 = scroll.scrollTop;
    const anchorAt = before.findIndex((_, i) => tops[i] + heights[i] > top0);
    const anchor = anchorAt >= 0 ? before[anchorAt].key : null;
    const anchorOff = anchorAt >= 0 ? top0 - tops[anchorAt] : 0;
    set = next;
    lines = linesFor(next);
    const changed = before.map((l) => l.key).join("\n") !== lines.map((l) => l.key).join("\n");
    // A lit bracket whose row went passes the light to its lane; one whose lane leaves passes it as the lane would.
    const litMark = lit ? marks.get(lit) : undefined;
    if (lit && !litMark && litLane && !lines.some((l) => l.key === lit)) lit = litLane;
    const litOn = litMark ? litMark.mark.lane : lit;
    if (litOn && !lines.some((l) => l.key === litOn)) {
      const old = before.flatMap((l) => (l.kind === "lane" ? [l.lane] : []));
      lit = M.passLight(old, next, litOn);
    }
    if (!lit || !marks.has(lit)) litLane = null;
    const workers = lines.filter((l) => l.kind === "lane" && l.lane.kind === "worker").length;
    const others = lines.reduce((a, l) => a + (l.kind === "lane" && l.lane.kind === "worker" ? 0 : heightOf(l)), 0);
    const room = Math.floor(((scroll.clientHeight || 800) - (head.offsetHeight || 20 * z()) - others) / (M.LANE_H * z()));
    // Thin or back only when the set changes, or the view's room does.
    if (changed || room !== lastRoom) thin = M.thinNext(thin, workers, room);
    lastRoom = room;
    layout();
    if (!changed) return;
    // The scroll anchor: the first lane in view keeps its place.
    const ai = anchor ? lines.findIndex((l) => l.key === anchor) : -1;
    if (ai >= 0) scroll.scrollTop = tops[ai] + anchorOff;
    const top1 = scroll.scrollTop;
    if (still()) return;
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

  function heightOf(l: Line): number {
    if (l.kind === "host") return 30 * z();
    const k = l.lane.kind;
    if (k === "worker") return (thin ? M.THIN_H : M.LANE_H) * z();
    return (k === "admiral" ? 60 : k === "fleet" ? 40 : 30) * z();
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

  const FACE: Record<string, number> = { admiral: 40, fleet: 28, project: 20 };

  function laneSig(l: M.Lane): string {
    const s = l.live;
    return JSON.stringify([l.kind, laneName(l), l.agent, l.face, s?.id, s?.state, s?.foreground_program, s?.title, s?.label, l.scope && s ? skipperStateWord(l.scope) : null, thin, z(), narrow()]);
  }

  function drawLane(el: HTMLElement, l: M.Lane) {
    const worker = l.kind === "worker";
    el.className = `rec-line rec-lane k-${l.kind}` + (worker && thin ? " thin" : "");
    el.setAttribute("aria-level", String((framed ? 2 : 1) + (worker ? 1 : 0)));
    const name = h("div", "rec-name");
    if (worker) {
      name.append(l.live ? agentIcon(l.live, thin ? 8 : 12) : programIcon(l.agent, thin ? 8 : 12));
      if (!thin) name.append(h("span", "rec-lane-name", workerName(l)), h("span", "rec-id", (l.id ?? "").slice(0, 8)));
    } else {
      const px = FACE[l.kind];
      if (l.face && px) {
        const f = skipperFace(l.kind === "admiral" ? null : l.scope, px);
        // A face with no running Skipper, or a done one, does not move.
        if (!l.live || l.live.state === "done") f.classList.add("still");
        name.append(f);
      }
      name.append(h("span", "rec-lane-name", laneName(l)));
      const word = l.scope && l.live ? skipperStateWord(l.scope) : null;
      if (word) name.append(h("span", `sk-state w-${word.key}`, word.text));
    }
    if (worker && (thin || narrow())) el.title = [workerName(l), l.agent ?? "", (l.id ?? "").slice(0, 8)].filter(Boolean).join(" · ");
    else el.removeAttribute("title");
    const time = h("div", "rec-time");
    const track = h("div", "rec-track");
    time.append(track);
    el.replaceChildren(name, time);
    return track;
  }

  /** A Host block's head, framed as Crew frames a Host. */
  function drawHost(el: HTMLElement, l: Extract<Line, { kind: "host" }>) {
    el.className = "rec-line rec-host";
    el.setAttribute("aria-level", "1");
    const name = h("div", "rec-name mission-host-head");
    name.append(...(hostsNow.get(l.host)?.head() ?? []));
    el.setAttribute("aria-label", name.textContent ?? "");
    el.replaceChildren(name, h("div", "rec-time"));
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
   * A lane's bars at the window's scale: each session's spans, the wait
   * labels, "stalled", and a dotted end for a lost session. It writes
   * positions, and words only where they change.
   */
  function paint(n: LaneNode, l: M.Lane, start: number, end: number, now: number, tw: number, least: number, margin: number, words = true) {
    const bars: M.Bar[] = [];
    for (const r of l.runs) {
      const b = M.barOf(r, start, end, now, tw, least, margin);
      if (b) bars.push(b);
    }
    const segs = bars.flatMap((b) => b.segs);
    pool(n.segs, segs.length, n.track, "rec-seg");
    segs.forEach((s, i) => {
      const el = n.segs[i];
      const cls = `rec-seg s-${s.state}`;
      if (el.className !== cls) el.className = cls;
      el.style.left = `${s.x0}px`;
      el.style.width = `${Math.max(1, s.x1 - s.x0)}px`;
      if (!words) return;
      if (s.state === "waiting") {
        const text = waitText(s);
        setAttr(el, "role", "img");
        setAttr(el, "title", `${text} · ${clockTime(s.from)} · ${dur(s.to - s.from)}`);
        setAttr(el, "aria-label", t("recorder.waitLabel", { wait: text, start: clockTime(s.from), time: dur(s.to - s.from) }));
      } else if (el.hasAttribute("title")) {
        el.removeAttribute("title");
        el.removeAttribute("aria-label");
        el.removeAttribute("role");
      }
    });
    // The brackets: under the bar, from the send to the end, at least the bar's least width.
    const own = marksByLane.get(l.key) ?? [];
    const level = (framed ? 2 : 1) + (l.kind === "worker" ? 1 : 0) + 1;
    const placed: { m: M.TaskMark; x: M.BracketX }[] = [];
    for (const m of own) {
      const x = M.bracketOf(m, start, end, now, tw, least, margin);
      if (x) placed.push({ m, x });
    }
    pool(n.tasks, placed.length, n.track, "rec-task");
    if (words) setAttr(n.track, "role", placed.length ? "group" : "none");
    placed.forEach(({ m, x }, i) => {
      const el = n.tasks[i];
      const cls = `rec-task lv-${m.level}` + (m.pending ? " pending" : "") + (x.open0 ? " open0" : "") + (x.open1 ? " open1" : "") + (m.key === lit ? " lit" : "");
      if (el.className !== cls) el.className = cls;
      el.style.left = `${x.x0}px`;
      el.style.width = `${Math.max(1, x.x1 - x.x0)}px`;
      if (!words) return;
      el.dataset.key = m.key;
      setAttr(el, "role", "treeitem");
      setAttr(el, "aria-level", String(level));
      setAttr(el, "aria-selected", String(m.key === lit));
      const info = marks.get(m.key);
      if (!info) return;
      const said = markSaid(info, now);
      setAttr(el, "aria-label", said.join(", "));
      setAttr(el, "title", said.join(" · "));
    });
    // Labels: none on a thin lane. A wait's kind after its span; a task's words after its bracket; "stalled" after a working bar, now only.
    type Cand = { x: number; text?: string; cls?: string; mark?: MarkInfo };
    const cands: Cand[] = [];
    if (!(l.kind === "worker" && thin) && !margin) {
      const liveBar = l.live ? bars.find((b) => b.run.end === null && b.run.id === l.live!.id) : null;
      const lastSeg = liveBar?.segs[liveBar.segs.length - 1];
      if (liveBar && lastSeg?.state === "working" && l.live?.program_status?.stalled) cands.push({ x: liveBar.x1, text: t("recorder.stalled"), cls: "rec-label" });
      for (const b of bars) for (const sg of b.segs) if (sg.state === "waiting") cands.push({ x: sg.x1, text: waitText(sg), cls: "rec-label w" });
      for (const { m, x } of placed) {
        const info = marks.get(m.key);
        if (info && !x.open1) cands.push({ x: x.x1, mark: info });
      }
    }
    const fit = M.fitLabels(cands, tw);
    const places = fit.filter((p) => !p.mark) as (Cand & { room: number; text: string; cls: string })[];
    const tplaces = fit.filter((p) => p.mark) as (Cand & { room: number; mark: MarkInfo })[];
    pool(n.tlabels, tplaces.length, n.track, "rec-label t");
    tplaces.forEach((p, i) => {
      const el = n.tlabels[i];
      el.style.left = `${p.x}px`;
      el.style.maxWidth = `${p.room}px`;
      if (words) taskLabel(el, p.mark);
    });
    pool(n.labels, places.length, n.track, "rec-label");
    places.forEach((p, i) => {
      const el = n.labels[i];
      if (el.className !== p.cls) el.className = p.cls;
      setText(el, p.text);
      el.style.left = `${p.x}px`;
      el.style.maxWidth = `${p.room}px`;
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
    setAttr(n.el, "aria-label", [laneName(l), l.kind === "worker" ? l.agent ?? "" : "", stateWord(l), span].filter(Boolean).join(", "));
  }

  // ---- Drawing ----

  /** Rebuilds the lanes when the data changed, then draws. `force`: rebuild anyway. */
  function draw(force = false) {
    if (!shown || dragging) return;
    const now = Date.now();
    const sig = signature();
    const sweep = win.follow && now - lastSweep >= SWEEP && !hover;
    if (force || sweep || sig !== dataSig) {
      dataSig = sig;
      if (sweep) full = true;
      rebuild(now);
      updateSet(now);
      drawLines(now);
      readLogs(now);
    } else if (win.follow && now - lastTimeDraw >= M.tickEvery(win.len)) drawLines(now);
  }

  /** The person moved the window: the set is worked out again at once. */
  function moved() {
    full = true;
    draw(true);
  }

  /**
   * Draws the lines in view and the timeline at `now`. `margin`: px past each
   * edge of the timeline that bars still draw to, so a navigator drag can move
   * them as one transform.
   */
  function drawLines(now: number, margin = 0) {
    lastTimeDraw = now;
    if (!margin) drawSide(now);
    root.classList.toggle("narrow", narrow());
    root.style.setProperty("--name-w", `${nameW()}px`);
    const top = scroll.scrollTop;
    const vh = scroll.clientHeight || 800;
    const keep = new Set<string>();
    const { start, end } = M.range(win, now);
    const tw = timeW();
    const least = M.minBar(end - start);
    if (!margin) {
      flowLanes = [];
      flowTw = tw;
      flowStrip = strip.clientWidth || 1;
    }
    for (let i = 0; i < lines.length; i++) {
      if (tops[i] + heights[i] < top - vh || tops[i] > top + 2 * vh) continue;
      const l = lines[i];
      keep.add(l.key);
      let n = nodes.get(l.key);
      if (!n) {
        const el = h("div", "rec-line");
        el.dataset.key = l.key;
        el.setAttribute("role", "treeitem");
        el.tabIndex = -1;
        n = { el, sig: "", track: h("div"), segs: [], labels: [], marks: [], tasks: [], tlabels: [] };
        nodes.set(l.key, n);
        body.append(el);
      }
      const sig = l.kind === "host" ? JSON.stringify(["host", l.key, z(), framed]) : laneSig(l.lane);
      if (sig !== n.sig) {
        n.sig = sig;
        if (l.kind === "host") drawHost(n.el, l);
        else Object.assign(n, { track: drawLane(n.el, l.lane), segs: [], labels: [], marks: [], tasks: [], tlabels: [] });
      }
      n.el.style.top = `${tops[i]}px`;
      n.el.style.height = `${heights[i]}px`;
      n.el.classList.toggle("lit", l.key === lit);
      n.el.classList.toggle("dim", !!matched && !matched.has(l.key));
      // Waiting now: the name cell's amber band, as a waiting row in the tree.
      n.el.classList.toggle("band", l.kind === "lane" && l.lane.live?.state === "waiting");
      setAttr(n.el, "aria-selected", String(l.key === lit));
      if (l.kind === "lane") {
        paint(n, l.lane, start, end, now, tw, least, margin);
        if (!margin) flowLanes.push({ n, lane: l.lane });
      }
    }
    for (const [k, n] of nodes) {
      if (keep.has(k)) continue;
      n.el.remove();
      nodes.delete(k);
    }
    drawSends(start, end, now, tw, least, margin);
    drawAxis(start, end, tw, now, margin);
    drawNav(now);
  }

  // ---- Send ticks ----

  /** A lane's bar height in px: 14 on Admiral, 10 on a Skipper, 8 on a worker, 4 on a thin one. */
  const barH = (l: M.Lane) => (l.kind === "admiral" ? 14 : l.kind === "worker" ? (thin ? 4 : 8) : 10) * z();
  const sendEls: HTMLElement[] = [];

  /**
   * Each send tick: a 1px line at the send, from the sender's bar to the
   * bar of the lane the task draws on. Only where both lanes show. It never
   * runs along the time axis.
   */
  function drawSends(start: number, end: number, now: number, tw: number, least: number, margin = 0) {
    const at = new Map<string, number>();
    lines.forEach((l, i) => l.kind === "lane" && at.set(l.key, i));
    const out: { x: number; y0: number; y1: number; pending: boolean }[] = [];
    for (const { mark: m } of marks.values()) {
      if (!m.from) continue;
      const a = at.get(m.from);
      const b = at.get(m.lane);
      if (a === undefined || b === undefined) continue;
      const x = M.bracketOf(m, start, end, now, tw, least, margin);
      if (!x || x.open0) continue;
      const mid = (i: number) => tops[i] + heights[i] / 2;
      const la = (lines[a] as Extract<Line, { kind: "lane" }>).lane;
      const lb = (lines[b] as Extract<Line, { kind: "lane" }>).lane;
      const [y0, y1] = a < b ? [mid(a) + barH(la) / 2, mid(b) - barH(lb) / 2] : [mid(b) + barH(lb) / 2, mid(a) - barH(la) / 2];
      out.push({ x: x.at, y0, y1, pending: m.pending });
    }
    pool(sendEls, out.length, sendsEl, "rec-send");
    out.forEach((p, i) => {
      const el = sendEls[i];
      const cls = p.pending ? "rec-send pending" : "rec-send";
      if (el.className !== cls) el.className = cls;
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
    if (win.follow && !dragging && flowLanes.length + lines.length && (!still() || now - lastFlow >= 1000)) {
      lastFlow = now;
      flow(now);
    }
    flowing = requestAnimationFrame(frame);
  };

  const axisLabels = new Map<number, HTMLElement>();
  function drawAxis(start: number, end: number, tw: number, now: number, margin = 0) {
    const step = M.tickStep(end - start);
    const span = end - start;
    const x = (ms: number) => ((ms - start) / span) * tw;
    const pad = (margin / tw) * span;
    const at = M.ticks(start - pad, end + pad, step, zoneOffset(start));
    const seenTicks = new Set<number>();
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
      setText(el, axisTime(ms, step < 60000));
      el.style.left = `${px}px`;
    }
    for (const [ms, el] of axisLabels) {
      if (seenTicks.has(ms)) continue;
      el.remove();
      axisLabels.delete(ms);
    }
    const nx = x(now);
    nowLine.hidden = !(nx >= 0 && nx <= tw);
    nowLine.style.left = `${nameW() + nx}px`;
  }

  // ---- The log ----

  /**
   * Reads each Host's log when the window needs rows it lacks: on the first
   * show, when the window starts before the rows read, when it is much finer
   * than their merge, and after the Host connects again. Live changes come
   * from the sessions, so the open window needs no poll.
   */
  function readLogs(now: number) {
    const { start, end } = M.range(win, now);
    const minMs = Math.max(250, Math.floor((end - start) / timeW()));
    for (const hst of hostsNow.values()) {
      if (!hst.up) continue;
      const c = logs.get(hst.key);
      if (c?.pending) continue;
      const fresh = c && c.gen === hst.gen;
      if (fresh && start >= c.from && c.minMs <= 2 * minMs) continue;
      if (c && now - c.failedAt < 30_000) continue;
      // The first read covers the reach.
      const from = fresh ? start - win.len : Math.min(start, reachStart);
      const ask = hst.within(() => hst.log(from, now, minMs));
      if (!ask) {
        logs.set(hst.key, { gen: hst.gen, from: -Infinity, minMs: 0, asOf: 0, log: null, pending: false, failedAt: 0 });
        continue;
      }
      const entry: LogCache = { gen: hst.gen, from, minMs, asOf: now, log: c?.log ?? null, pending: true, failedAt: 0 };
      if (c) entry.asOf = c.asOf;
      logs.set(hst.key, entry);
      ask.then((log) => {
        if (logs.get(hst.key) !== entry) return;
        Object.assign(entry, { log, asOf: now, pending: false });
        // A read follows a window move, the first show or a new connection: the lanes are exactly those that overlap the window.
        full = true;
        draw(true);
      }, () => {
        if (logs.get(hst.key) !== entry) return;
        // The range stays unread, so the next read tries again after a wait.
        Object.assign(entry, { pending: false, failedAt: Date.now(), from: c?.from ?? Infinity, minMs: c?.minMs ?? Infinity });
      });
    }
  }

  // ---- The navigator ----

  /** The navigator's span: the reach, and the window when it reaches past it. */
  function navSpan(now: number) {
    const { start, end } = M.range(win, now);
    const s = Math.min(reachStart, start);
    return { s, e: Math.max(now + M.pad(win.len), end) };
  }
  let tickSig = "";
  /** The navigator at `now`. `width`: the strip's width when the caller knows it, so a drag reads no layout. */
  function drawNav(now: number, width?: number) {
    const w = width ?? (strip.clientWidth || 1);
    const { s, e } = navSpan(now);
    const px = (ms: number) => ((ms - s) / (e - s)) * w;
    const sig = JSON.stringify([dataSig.length, lanes.length, Math.round(s / 1000), Math.round(e / 10000), w]);
    if (sig !== tickSig) {
      tickSig = sig;
      // A tick at each session's start.
      const xs = new Set(lanes.flatMap((l) => l.runs.map((r) => Math.round(px(r.start)))));
      stripTicks.replaceChildren(...[...xs].map((v) => {
        const tk = h("span", "rec-strip-tick");
        tk.style.left = `${v}px`;
        return tk;
      }));
    }
    stripNow.style.left = `${px(now)}px`;
    const { start, end } = M.range(win, now);
    box.style.left = `${px(start)}px`;
    box.style.width = `${Math.max(6, px(end) - px(start))}px`;
    const at = win.follow ? now : win.at;
    const text = t("recorder.window", { start: clockTime(start), end: clockTime(at), span: dur(win.len) });
    setText(label, text);
    setAttr(box, "aria-valuetext", win.follow ? t("recorder.following", { window: text }) : text);
    setAttr(box, "aria-valuemin", String(Math.round(s / 1000)));
    setAttr(box, "aria-valuemax", String(Math.round(now / 1000)));
    setAttr(box, "aria-valuenow", String(Math.round(at / 1000)));
  }

  /** A new window, chosen by the person: the set of lanes is worked out again, and its length is kept. */
  function setWin(next: M.Win) {
    win = next;
    keepLen(win.len);
    moved();
  }

  /** The pointer on the strip: drag the box to pan, a handle to move that end, elsewhere to pick a range; a click centers there. */
  strip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const now = Date.now();
    const { s, e: en } = navSpan(now);
    const w = strip.clientWidth || 1;
    const rect = strip.getBoundingClientRect();
    const msAt = (cx: number) => s + ((cx - rect.left) / w) * (en - s);
    const target = e.target as HTMLElement;
    const handle = target.closest(".rec-handle");
    const onBox = target.closest(".rec-box");
    const from = M.range(win, now);
    const p0 = M.pad(win.len);
    const x0 = e.clientX;
    const t0 = msAt(x0);
    let moved_ = false;
    dragging = true;
    strip.setPointerCapture(e.pointerId);
    const tw = timeW();
    const move_ = (ev: PointerEvent) => {
      if (!moved_ && Math.abs(ev.clientX - x0) < 3) return;
      if (!moved_) {
        // The drag's first move: one draw with room past both edges, then only a transform until the drag ends.
        // The set of lanes stays as the drag began.
        drawLines(now, 2 * tw);
        root.classList.add("dragging");
      }
      moved_ = true;
      const t1 = msAt(ev.clientX);
      if (handle?.classList.contains("l")) win = M.between(Math.min(t1, from.end - p0 - M.MIN_LEN), from.end - p0, now, reachStart);
      else if (handle) win = M.between(from.start, Math.max(t1, from.start + M.MIN_LEN), now, reachStart);
      else if (onBox) win = M.pan({ ...win, follow: false, at: from.end - p0 }, t1 - t0, now, reachStart);
      else win = M.between(Math.min(t0, t1), Math.max(t0, t1), now, reachStart);
      // The old range to the new: x' = k·x + dx, on each drawn track and the axis. The labels keep their width.
      const to = M.range(win, now);
      const k = (from.end - from.start) / (to.end - to.start);
      const dx = ((from.start - to.start) / (to.end - to.start)) * tw;
      const nowAt = (r: { start: number; end: number }) => ((now - r.start) / (r.end - r.start)) * tw;
      const tf = `translateX(${dx}px) scaleX(${k})`;
      const un = k === 1 ? "" : `${1 / k} 1`;
      for (const n of nodes.values()) {
        n.track.style.transform = tf;
        for (const el of n.labels) el.style.scale = un;
      }
      axisTrack.style.transform = tf;
      sendsEl.style.transform = tf;
      for (const el of axisTrack.children) (el as HTMLElement).style.scale = un;
      nowLine.style.translate = `${nowAt(to) - nowAt(from)}px 0`;
      drawNav(now, w);
    };
    const up = (ev: PointerEvent) => {
      strip.removeEventListener("pointermove", move_);
      strip.removeEventListener("pointerup", up);
      strip.removeEventListener("pointercancel", up);
      dragging = false;
      root.classList.remove("dragging");
      for (const n of nodes.values()) {
        n.track.style.transform = "";
        for (const el of n.labels) el.style.scale = "";
      }
      axisTrack.style.transform = "";
      sendsEl.style.transform = "";
      for (const el of axisTrack.children) (el as HTMLElement).style.scale = "";
      nowLine.style.translate = "";
      if (!moved_ && !onBox && ev.type === "pointerup") {
        // A click outside the box: the window centers there, with the same length.
        win = M.settle({ len: win.len, at: t0 + win.len / 2, follow: false }, now, reachStart);
      }
      // The move ends: the set of lanes is worked out again.
      keepLen(win.len);
      moved();
    };
    strip.addEventListener("pointermove", move_);
    strip.addEventListener("pointerup", up);
    strip.addEventListener("pointercancel", up);
  });

  // ---- Lanes: the pointer ----

  scroll.addEventListener("scroll", () => requestAnimationFrame(() => shown && drawLines(Date.now())));
  // The sweep waits while the pointer is over the lanes.
  body.addEventListener("pointerenter", () => (hover = true));
  body.addEventListener("pointerleave", () => (hover = false));
  body.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    // The result chip opens the result; a bracket lights and does its row's click.
    const chip = target.closest<HTMLElement>(".rec-result");
    const task = chip ?? target.closest<HTMLElement>(".rec-task");
    if (task?.dataset.key && marks.has(task.dataset.key)) {
      e.stopPropagation();
      dom.focusBoard();
      lightKey(task.dataset.key, false);
      if (chip) runTarget(marks.get(task.dataset.key)!.hst, { result: marks.get(task.dataset.key)!.r }, false);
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

  // ---- Needs you and Results ----

  /** Today's time, else the date and time. */
  const when = (ms: number) => (daysAgo(ms) === 0 ? clockTime(ms) : dateTime(ms));

  /** The outcome's word on a Results row. */
  const OUTCOME: Record<string, () => string> = { failed: () => t("recorder.failed"), interrupted: () => t("recorder.interrupted"), unobserved: () => t("recorder.unobserved") };
  const outcomeWord = (o: string) => OUTCOME[o]?.() ?? t("state.done");

  /** A row's words: a need's word, the wait's words and its age; a lane's wait and its age. */
  function needWords(x: SideRow, now: number): string[] {
    const out: string[] = [];
    if (x.look) out.push(needWord(x.look.st) ?? "");
    const p = x.lane ? M.stateNow(x.lane) : null;
    if (p?.state === "waiting" && (x.kind === "wait" || x.look?.st === "approval")) out.push(waitText({ cause: p.cause ?? null, kind: p.kind ?? null, msg: p.msg ?? null }));
    if (x.since != null) out.push(dur(now - x.since));
    return out.filter(Boolean);
  }

  /** The row's title: the task's, or the lane's name. */
  const rowTitle = (x: SideRow) => (x.r ? titleOf(x.r) : x.lane ? laneName(x.lane) : "");

  /** The face or mark at the row's start: the task owner's face, a Skipper lane's face, a worker's agent mark. */
  function rowMark(x: SideRow): Node {
    const hst = hostsNow.get(x.hst);
    const run = <T,>(fn: () => T) => (hst ? hst.within(fn) : fn());
    if (x.r) return run(() => skipperFace(x.r!.owner === "grand" ? null : x.r!.owner, 20));
    const l = x.lane!;
    if (l.kind === "worker") return l.live ? agentIcon(l.live, 12) : programIcon(l.agent, 12);
    return run(() => skipperFace(l.kind === "admiral" ? null : l.scope, 20));
  }

  function sideItem(x: SideRow, cls: string, words: string[], low: Node[] = []): HTMLElement {
    const el = h("div", `rec-item ${cls}` + (x.key === sideLit ? " lit" : ""));
    el.dataset.key = x.key;
    el.id = `rec-side-${CSS.escape(x.key)}`;
    el.setAttribute("role", "listitem");
    const top = h("div", "rec-item-line");
    top.append(h("span", "rec-item-title", rowTitle(x)));
    if (x.r && x.look?.pane) top.append(agentIcon(x.look.pane, 12));
    if (x.kind === "result") {
      const b = h("button", "rec-result");
      b.type = "button";
      b.tabIndex = -1;
      b.innerHTML = RESULT_ICON;
      b.title = t("ledger.openResult");
      b.setAttribute("aria-label", t("ledger.openResult"));
      top.append(b);
    }
    const line = h("div", "rec-item-line rec-item-words");
    line.append(...(words.length ? [h("span", "rec-item-said", words.join(" · "))] : []), ...low);
    el.append(rowMark(x), top, line);
    el.setAttribute("aria-label", [rowTitle(x), ...words, ...low.map((n) => n.textContent ?? "")].filter(Boolean).join(", "));
    return el;
  }

  /** A Needs you row. Amber only while its session waits now: live state, not the ledger. */
  function needItem(x: SideRow, now: number): HTMLElement {
    const live = x.lane?.live?.state === "waiting" && (x.kind === "wait" || x.look?.st === "approval");
    return sideItem(x, "rec-need" + (live ? " band" : ""), needWords(x, now));
  }

  /** A Results row: the outcome, the commit chip and the time; the result chip at the end of the title line. */
  function resultItem(x: SideRow): HTMLElement {
    const r = x.r!;
    const c = M.resultChips(r);
    const low: HTMLElement[] = [h("span", "rec-item-outcome" + (c.outcome === "failed" ? " f" : ""), outcomeWord(c.outcome))];
    if (c.commit) {
      const el = h("span", "rec-commit", c.commit);
      el.title = r.commit_ref!;
      low.push(el);
    }
    if (c.at !== null) low.push(h("span", "rec-item-at", when(c.at)));
    return sideItem(x, "rec-res", [], low);
  }

  /** Draws the column when what it shows changed. */
  function drawSide(now: number) {
    const ages = needRows.map((x) => (x.since != null ? dur(now - x.since) : null));
    const sig = JSON.stringify([
      needRows.map((x) => [x.key, x.look?.st, x.r ? titleOf(x.r) : x.lane ? laneName(x.lane) : "", x.lane?.live?.state, x.lane ? M.stateNow(x.lane) : null, x.look?.pane?.id]),
      ages, resultRows.map((x) => [x.key, x.r!.updated_at, x.r!.outcome, x.r!.commit_ref, titleOf(x.r!)]), sideLit, z(), clockTime(0), daysAgo(0, now),
    ]);
    root.classList.toggle("stacked", root.clientWidth > 0 && root.clientWidth < 900 * z());
    if (sig === sideSig) return;
    sideSig = sig;
    needsHead.replaceChildren(h("span", "", t("skippers.wordNeeds")), ...(needRows.length ? [h("span", "rec-side-count", String(needRows.length))] : []));
    needsList.replaceChildren(...needRows.map((x) => needItem(x, now)));
    resultsHead.replaceChildren(h("span", "", t("recorder.results")), ...(resultRows.length ? [h("span", "rec-side-count", String(resultRows.length))] : []));
    resultsList.replaceChildren(...resultRows.map(resultItem));
    if (sideLit) side.setAttribute("aria-activedescendant", `rec-side-${CSS.escape(sideLit)}`);
    else side.removeAttribute("aria-activedescendant");
  }

  const sideRows = () => [...needRows, ...resultRows];
  const inSide = () => document.activeElement === side;

  /** Lights a row of the column, and its lane or bracket in the lanes. */
  function lightSide(key: string | null) {
    sideLit = key;
    const x = sideRows().find((y) => y.key === key);
    if (x?.light) lightKey(x.light);
    else drawSide(Date.now());
    const el = key ? side.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`) : null;
    el?.scrollIntoView({ block: "nearest" });
  }

  /** A row's act, as the Ledger's: Enter its click, Shift+Enter its icon, maximize the pane. A lane that waits: its session. */
  function actSide(x: SideRow, alt: boolean, max: boolean) {
    if (x.r) return actRow(x.hst, x.r.uid, alt, max);
    const s = x.lane?.live;
    if (!s || s.state === "done") return;
    const hst = hostsNow.get(x.hst);
    if (hst && !hst.up) return;
    if (framed && hst) hst.focus();
    closeMission(s.id, max);
  }

  /** The keys' regions, in Tab order: the lanes, the column, the navigator. */
  function region(dir: 1 | -1) {
    const at = inSide() ? 1 : document.activeElement === box ? 2 : 0;
    const next = (at + dir + 3) % 3;
    if (next === 0) dom.focusBoard();
    else if (next === 2) box.focus();
    else {
      side.focus();
      if (!sideLit && sideRows().length) lightSide(sideRows()[0].key);
    }
  }

  side.addEventListener("mousedown", (e) => {
    e.preventDefault();
    side.focus();
  });
  side.addEventListener("click", (e) => {
    const target = e.target as HTMLElement;
    const el = target.closest<HTMLElement>(".rec-item");
    const x = el?.dataset.key ? sideRows().find((y) => y.key === el.dataset.key) : undefined;
    if (!x) return;
    lightSide(x.key);
    if (target.closest(".rec-result") && x.r) runTarget(x.hst, { result: x.r }, false);
    else actSide(x, false, false);
  });

  // ---- The light and the acts ----

  function lightKey(key: string | null, scrollTo = true) {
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
   * The stops, in order: each lane, and after it its brackets in the window,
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

  /** Runs a bracket's target in its Host: the pane (maximized with `max`), the owning Skipper, or the result. */
  function runTarget(hstKey: string, tg: Target, max: boolean) {
    const hst = hostsNow.get(hstKey);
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
   * A bracket's act, as its Ledger row: Enter its click, Shift+Enter (`alt`)
   * its icon, the maximize key whichever of the two is the pane. From the
   * row and the sessions now.
   */
  function actRow(hstKey: string, uid: string, alt: boolean, max: boolean) {
    const hst = hostsNow.get(hstKey);
    if (!hst?.up) return;
    const tg = hst.within(() => {
      const r = ledgerRows().find((e) => e.uid === uid);
      return r ? taskTargets(taskLook(r), finished(r)) : null;
    });
    if (!tg) return;
    const pick = M.pickTarget(tg, alt, max);
    if (pick) runTarget(hstKey, pick, max);
  }

  /** On a lane: goes to its session when it runs. On a bracket: its row's act. `max`: maximized. `alt`: Shift+Enter. */
  function act(max: boolean, alt = false) {
    const x = lit ? marks.get(lit) : undefined;
    if (x) return actRow(x.hst, x.r.uid, alt, max);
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
    if (cmd === "region" || cmd === "region-back") {
      region(cmd === "region" ? 1 : -1);
      return true;
    }
    // Esc in the column or on the navigator: the keys go back to the lanes.
    if (cmd === "close" && (inSide() || document.activeElement === box)) {
      dom.focusBoard();
      return true;
    }
    if (inSide()) {
      const x = sideRows().find((y) => y.key === sideLit);
      switch (cmd) {
        case "up":
        case "down": {
          const next = M.stepIn(sideRows().map((y) => y.key), sideLit, cmd === "down" ? 1 : -1);
          if (next) lightSide(next);
          return true;
        }
        case "go":
        case "go-alt":
        case "go-max":
          if (x) actSide(x, cmd === "go-alt", cmd === "go-max");
          return true;
      }
    }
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
      cancelAnimationFrame(flowing);
      flowing = 0;
    },
    /** The board closed: the light, the lines and what the view saw go. The logs are read again on the next open. */
    reset() {
      lit = null;
      sideLit = null;
      sideSig = "";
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
      logs.clear();
      opened = Date.now();
    },
  };
}
