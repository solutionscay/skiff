/**
 * The Recorder (#306): Mission control's second view. The ledger's work on a
 * time axis, in one lane for each coordinator, with the link tree in the name
 * column. It reads the Ledger's units and the sessions, the same model as the
 * Ledger panel, and draws only what they hold. recorderModel.ts does the sums.
 *
 * The name column stays in place; the timeline shows the window. The
 * navigator at the foot shows the whole reach with the window as a box. A
 * window that ends at now follows, as "the last N", and its scale stays fixed.
 * Rows draw only in the scroll view plus one screen above and below, and keep
 * their node by key. A window change is instant.
 */
import type { SessionInfo } from "../../platform/types";
import { agentIcon } from "../../appearance/agentIcon";
import { skiffAgentName } from "../../app/skiffAgent";
import { S, sessions } from "../../app/state";
import { h, setAttr, setText } from "../../ui/dom";
import { t, tn } from "../../i18n";
import { axisTime, clockTime, localMidnight, zoneOffset } from "../../i18n/time";
import { openLedgerResult } from "../../terminal/peek";
import { ledgerRows, titleOf, type Entry } from "../ledgerStore";
import { needWord, taskTargets, units, type Target } from "../ledgerModel";
import { fuzzy, taskTitle } from "../model";
import { skipperFace } from "../skipperFace";
import { skipperStateWord } from "../skippersView";
import { treeSections } from "../tree";
import { closeMission } from "../missionMotion";
import type { BoardCommand } from "../missionLayout";
import * as M from "./recorderModel";

const RESULT_ICON = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M2 .65h4L8.35 3v6.35H2z"/><path d="M5.8.65V3.2h2.55"/></svg>';
const CHEVRON = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M2 3.5 5 6.5 8 3.5"/></svg>';

/** One Host the Recorder draws: a block of lanes, framed when there is more than one. */
export interface RecHost {
  /** Its connection entry, as a string. */
  key: string;
  up: boolean;
  /** Runs `fn` with this Host's sessions, rows and settings. */
  within<T>(fn: () => T): T;
  /** Its frame head: icon, name, and counts or the connection state. */
  head(): Node[];
  /** Puts this Host on the page, so a pane of it can open. */
  focus(): void;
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
  body.append(nowLine);
  scroll.append(head, body);
  const foot = h("div", "rec-foot");
  const footName = h("div", "rec-foot-name");
  const label = h("div", "rec-window");
  const presets = h("div", "rec-presets");
  presets.setAttribute("role", "group");
  presets.setAttribute("aria-label", t("recorder.presetsAria"));
  footName.append(label, presets);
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
  main.append(scroll, foot);
  // Needs you and Results: the Ledger's model in a second layout.
  const side = h("div", "rec-side");
  const needsHead = h("div", "rec-side-head");
  const needsList = h("div", "rec-side-list rec-needs");
  const resultsHead = h("div", "rec-side-head");
  const resultsList = h("div", "rec-side-list rec-results");
  side.append(needsHead, needsList, resultsHead, resultsList);
  root.append(main, side);
  parent.append(root);

  const presetBtns = new Map<M.Preset, HTMLButtonElement>();
  for (const p of M.PRESETS) {
    const b = h("button", "rec-preset", p === "today" ? t("recorder.today") : p === "all" ? t("recorder.all") : "");
    b.type = "button";
    b.tabIndex = -1;
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => setWin(M.preset(p, win, Date.now(), reachStart)));
    presets.append(b);
    presetBtns.set(p, b);
  }

  // ---- State ----

  let win: M.Win = M.growing("today");
  let folds: M.Folds = { lanes: new Map(), runs: new Set() };
  let lanes: M.Lane[] = [];
  let lines: M.Line[] = [];
  /** The Hosts of the last rebuild, by key; `framed`: each block has its head. */
  let hostsNow = new Map<string, RecHost>();
  let framed = false;
  /** When this open view first saw each wait (Decision 4). `opening`: the next look is the first. */
  let waits = new Map<string, number | null>();
  let opening = true;
  let needs: M.Row[] = [];
  let results: M.Row[] = [];
  let sideSig = "";
  let tops: number[] = [];
  let heights: number[] = [];
  let reachStart = Date.now();
  /** Where today's work starts: the first send today, or open work from before. Now when there is none. */
  let todayStart = Date.now();
  let noRows = true;
  /** The growing window's start as drawn: it eases toward a new start. */
  let easedStart: number | null = null;
  let easedAt = 0;
  let lit: string | null = null;
  let dataSig = "";
  let lastTimeDraw = 0;
  let dragging = false;
  let shown = false;
  /** A line's node. `endW`: the end label's width, read once after it changes; `x1`: where its bar ends now. */
  type Node = { el: HTMLElement; sig: string; bar: HTMLElement; end: HTMLElement; start: HTMLElement; track?: HTMLElement; endSig?: string; endW?: number; startW?: number; x0?: number; x1?: number };
  const nodes = new Map<string, Node>();
  /** Each line's signature since the last rebuild. */
  const sigs = new Map<string, string>();
  let matched: Set<string> | null = null;

  const z = () => appZoom();
  const narrow = () => root.clientWidth > 0 && root.clientWidth < 600 * z();
  /** Below 900px at zoom 1, Needs you and Results go under the timeline. */
  const stacked = () => root.clientWidth > 0 && root.clientWidth < 900 * z();
  const nameW = () => (narrow() ? 132 : 320) * z();
  const timeW = () => Math.max(1, scroll.clientWidth - nameW());

  // ---- Words ----

  function dur(ms: number): string {
    const d = M.durParts(ms);
    if (!d.h && !d.m) return tn("recorder.dur.s", d.s);
    if (!d.h) return tn("recorder.dur.m", d.m);
    return d.m ? t("recorder.dur.hm", { h: d.h, m: d.m }) : tn("recorder.dur.h", d.h);
  }
  for (const [p, b] of presetBtns) if (p !== "today" && p !== "all") b.textContent = dur(p === "15m" ? 15 * 60000 : p === "1h" ? 3600000 : 4 * 3600000);

  const chipWord: Record<M.Chip, () => string> = {
    failed: () => t("recorder.failed"), interrupted: () => t("recorder.interrupted"), unobserved: () => t("recorder.unobserved"),
    gone: () => t("ledger.needGone"), elsewhere: () => t("ledger.elsewhere"), reported: () => t("recorder.reported"), flushed: () => t("ledger.resultFlushed"),
  };

  /** The pane chip's text: the session name while the pane exists, else the first 8 characters of its id. */
  const paneText = (p: NonNullable<M.Row["pane"]>) => (p.session ? taskTitle(p.session) : p.id.slice(0, 8));

  /** The state word in a row's accessible name and end label. */
  function stateText(x: M.Row): string {
    if (x.need && x.r.state !== "done") return needWord(x.need) ?? "";
    if (x.bar.kind === "working") return t("state.working");
    if (x.bar.kind === "done" || x.bar.kind === "failed" || x.r.state === "done") return t("state.done");
    return t("state.idle");
  }

  /** The wait words: the need word, then the session's cause or the program's kind and message. */
  function waitWords(x: M.Row): string[] {
    const out = [needWord(x.need!) ?? ""];
    const w = x.wait;
    if (w?.kind || w?.msg) out.push([w.kind, w.msg].filter(Boolean).join(": "));
    else if (w?.cause) out.push(w.cause);
    return out;
  }

  // ---- The model ----

  /** The lanes' Skippers in tree order, read inside one Host, with the Skippers list's word. */
  function seeds(): M.LaneSeed[] {
    const all = [...sessions.values()];
    const live = (scope: string) => all.find((s) => s.skipper === scope && s.state !== "done") ?? null;
    const out: M.LaneSeed[] = [{ owner: "grand", kind: "admiral", name: skiffAgentName(), session: all.find((s) => s.coordinator && s.state !== "done") ?? null }];
    for (const sec of treeSections(false)) {
      if (sec.fleet) out.push({ owner: `fleet:${sec.fleet}`, kind: "fleet", name: sec.fleet, session: live(`fleet:${sec.fleet}`) });
      for (const p of sec.projects) out.push({ owner: p.name, kind: "project", name: p.name, session: live(p.name) });
    }
    for (const x of out) x.word = x.session ? skipperStateWord(x.owner) : null;
    return out;
  }

  /** What the lanes show, in every Host, so an unchanged tick does not rebuild them. */
  function signature(): string {
    const per = dom.hosts().map((hst) => [hst.key, hst.up, hst.up && hst.within(() => {
      const ss = [...sessions.values()].map((s) => [s.id, s.state, s.started_at, s.title, s.foreground_program, s.waiting_cause, s.program_status?.kind, s.program_status?.msg, s.program_status?.stalled, s.skipper, s.coordinator]);
      return [ledgerRows(), ss, S.projects.map((p) => [p.name, p.fleet])];
    })]);
    // The zoom and the width change the grid: a change lays it out again.
    return JSON.stringify([per, search.value, [...folds.lanes], [...folds.runs], z(), root.clientWidth]);
  }

  function rebuild(now: number) {
    const hosts = dom.hosts();
    hostsNow = new Map(hosts.map((x) => [x.key, x]));
    framed = hosts.length > 1 || (hosts.length === 1 && !hosts[0].up);
    lanes = [];
    lines = [];
    const starts: number[] = [];
    const todays: number[] = [];
    const midnight = localMidnight(now);
    for (const hst of hosts) {
      const key = framed ? hst.key : "";
      if (framed) lines.push({ kind: "host", key: `host:${hst.key}`, host: hst.key });
      if (!hst.up) continue;
      const block = hst.within(() => {
        for (const r of ledgerRows()) {
          const at = Date.parse(r.sent_at);
          starts.push(at);
          if (at >= midnight || r.state !== "done") todays.push(at);
        }
        return M.buildLanes({ units: units(null), seeds: seeds(), session: (id) => sessions.get(id), now, host: key });
      });
      // Lanes with a Skipper that runs, and every lane that owns rows.
      const shown = block.filter((l) => l.session || l.rows.length || l.owner === "grand");
      lanes.push(...shown);
      lines.push(...M.visibleLines(shown, folds));
    }
    const valid = starts.filter((x) => !Number.isNaN(x));
    reachStart = valid.length ? Math.min(...valid) : now;
    noRows = !valid.length;
    const today = todays.filter((x) => !Number.isNaN(x));
    todayStart = today.length ? Math.min(...today) : now;
    const q = search.value.trim();
    matched = q ? new Set(lines.filter((l) => fuzzy(q, matchText(l)) >= 0).map((l) => l.key)) : null;
    needs = M.needRows(lanes);
    results = M.resultRows(lanes);
    waits = M.waitsSeen(waits, needs.map((x) => x.key), now, opening);
    opening = false;
    if (lit && !lines.some((l) => l.key === lit) && !needs.some((x) => x.key === lit)) lit = null;
  }

  function matchText(l: M.Line): string {
    if (l.kind === "host") return "";
    if (l.kind === "lane") return l.lane.name;
    const x = l.row;
    return [titleOf(x.r), x.kind === "request" ? x.r.task : "", x.pane ? paneText(x.pane) : "", x.pane?.id ?? "", l.lane.name].join(" ");
  }

  // ---- Layout ----

  function heightOf(l: M.Line): number {
    if (l.kind === "host") return 30 * z();
    if (l.kind === "lane") return (l.lane.kind === "admiral" ? 60 : l.lane.kind === "fleet" ? 40 : 30) * z();
    return (narrow() && l.row.kind !== "fold" ? 40 : 20) * z();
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
  }

  // ---- Lines ----

  const face = (scope: string | null, px: number, still: boolean) => {
    const f = skipperFace(scope, px);
    if (still) f.classList.add("still");
    return f;
  };

  function laneSig(l: Extract<M.Line, { kind: "lane" }>): string {
    return JSON.stringify(["lane", l.lane.owner, l.lane.name, l.lane.session?.id, l.lane.session?.state, l.lane.word, l.folded, l.lane.rows.length, l.lane.waiting, l.lane.working, z(), narrow()]);
  }

  function drawLane(el: HTMLElement, l: Extract<M.Line, { kind: "lane" }>) {
    const lane = l.lane;
    const px = lane.kind === "admiral" ? 40 : lane.kind === "fleet" ? 28 : 20;
    const still = !lane.session || lane.session.state === "done";
    el.className = `rec-line rec-lane k-${lane.kind}` + (M.quietLane(lane) ? " quiet" : "");
    el.style.setProperty("--face", String(px));
    el.setAttribute("aria-level", "1");
    if (lane.rows.length) el.setAttribute("aria-expanded", String(!l.folded));
    else el.removeAttribute("aria-expanded");
    const name = h("div", "rec-name");
    const word = lane.word ?? null;
    name.append(face(lane.kind === "admiral" ? null : lane.owner, px, still), h("span", "rec-lane-name", lane.name));
    if (l.folded && (lane.waiting || lane.working)) {
      const roll = h("span", "mission-roll");
      if (lane.waiting) roll.append(h("span", "w", tn("mission.wait", lane.waiting)));
      if (lane.working) roll.append(h("span", "g", tn("mission.working", lane.working)));
      name.append(roll);
    }
    if (word) name.append(h("span", `sk-state w-${word.key}`, word.text));
    if (lane.rows.length) {
      const chev = h("span", "rec-chev" + (l.folded ? " closed" : ""));
      chev.innerHTML = CHEVRON;
      name.append(chev);
    }
    el.setAttribute("aria-label", [lane.name, word?.text ?? ""].filter(Boolean).join(", "));
    el.replaceChildren(name, h("div", "rec-time"));
  }

  /** A Host block's head, framed as Crew frames a Host. */
  function drawHost(el: HTMLElement, l: Extract<M.Line, { kind: "host" }>) {
    el.className = "rec-line rec-host";
    el.setAttribute("aria-level", "1");
    el.removeAttribute("aria-expanded");
    const name = h("div", "rec-name mission-host-head");
    name.append(...(hostsNow.get(l.host)?.head() ?? []));
    el.setAttribute("aria-label", name.textContent ?? "");
    el.replaceChildren(name, h("div", "rec-time"));
  }

  function rowSig(l: Extract<M.Line, { kind: "row" }>, i: number): string {
    const x = l.row;
    return JSON.stringify(["row", x.key, x.kind, x.depth, x.st, x.r, x.pane ? [paneText(x.pane), x.pane.session ? agentIconKey(x.pane.session) : null] : null, x.samePane, x.band, x.link, x.rail, rails(i), x.need, x.stalled, x.chips, x.reported, x.result, x.count, x.face, x.wait, x.bar.kind, x.finished, x.sends, x.commit, z(), narrow()]);
  }
  const agentIconKey = (s: SessionInfo) => [s.foreground_program, s.title, s.label, s.command];

  /** The rails through line `i`: the lane's rail (depth 1) and the run's (depth 2), each with its kind; `last`: it ends here. */
  function rails(i: number): { v1: M.LinkKind | null; last1: boolean; v2: M.LinkKind | null; last2: boolean } {
    const l = lines[i] as Extract<M.Line, { kind: "row" }>;
    const x = l.row;
    let more1 = false;
    let v2: M.LinkKind | null = null;
    let more2 = false;
    for (let j = i + 1; j < lines.length; j++) {
      const n = lines[j];
      if (n.kind !== "row" || n.lane !== l.lane) break;
      if (n.row.depth === 1) {
        more1 = true;
        break;
      }
      if (x.depth === 2 && n.row.run === x.run) {
        more2 = true;
        v2 = M.strongest(v2 ?? "quiet", n.row.link);
      }
    }
    return { v1: x.rail, last1: !more1 && x.depth === 1, v2: x.depth === 2 ? M.strongest(v2 ?? "quiet", x.link) : null, last2: !more2 };
  }

  function drawRow(el: HTMLElement, l: Extract<M.Line, { kind: "row" }>, i: number) {
    const x = l.row;
    const r = x.r;
    el.className = `rec-line rec-row k-${x.kind}` + (x.band ? " band" : "") + (M.quiet(x) ? " quiet" : "");
    el.style.setProperty("--x1", String(laneRailX(l.lane)));
    el.setAttribute("aria-level", String(x.depth + 1));
    if (x.kind === "fold") el.setAttribute("aria-expanded", "false");
    else if (x.finished && x.kind === "request") el.setAttribute("aria-expanded", "true");
    else el.removeAttribute("aria-expanded");
    const name = h("div", "rec-name");
    const rs = rails(i);
    const v1 = h("span", `rec-v v1 l-${rs.v1}` + (rs.last1 ? " last" : ""));
    name.append(v1);
    if (rs.v2) name.append(h("span", `rec-v v2 l-${rs.v2}` + (rs.last2 ? " last" : "")));
    name.append(h("span", `rec-stub d${x.depth} l-${x.link}`));
    const cell = h("span", "rec-cell");
    const title = titleOf(r);
    if (x.kind === "request") {
      cell.append(h("span", "rec-req", t("recorder.request")));
      if (x.face !== undefined) cell.append(face(x.face, 16, false));
      cell.append(h("span", "rec-title", title), h("span", "rec-task", r.task.replace(/\s+/g, " ")));
      el.title = `${title}\n${r.task}`;
    } else if (x.kind === "handoff") {
      cell.append(h("span", "rec-arrow", "→"), face(x.face ?? null, 16, false), h("span", "rec-title", title));
      el.removeAttribute("title");
    } else if (x.kind === "inbound") {
      cell.append(face(x.face ?? null, 20, false), h("span", "rec-title", title));
      el.removeAttribute("title");
    } else if (x.kind === "fold") {
      cell.append(h("span", "rec-title", title));
      el.removeAttribute("title");
    } else {
      if (x.samePane) cell.append(h("span", "rec-same", t("recorder.samePane")));
      else if (x.pane) {
        const chip = h("span", "rec-chip");
        if (x.pane.session) chip.append(agentIcon(x.pane.session, 12));
        chip.append(h("span", "", paneText(x.pane)));
        cell.append(chip);
      } else if (r.elsewhere) cell.append(h("span", "rec-chip", t("ledger.elsewhere")));
      cell.append(h("span", "rec-title", title));
      el.removeAttribute("title");
    }
    name.append(cell);
    const time = h("div", "rec-time");
    const track = h("div", "rec-track");
    const bar = h("div", `rec-bar b-${x.bar.kind}`);
    const end = h("div", "rec-end");
    const start = h("div", "rec-start");
    // Sent again to the same pane: one bar, "sent ×N" at its left end.
    if (x.kind === "task" && x.sends > 1) start.append(h("span", "rec-tag", t("recorder.sentAgain", { count: x.sends })));
    else start.hidden = true;
    track.append(bar, start, end);
    time.append(track);
    const pane = x.pane ? paneText(x.pane) : r.elsewhere ? t("ledger.elsewhere") : "";
    el.setAttribute("aria-label", x.kind === "fold" ? `${title}, ${tn("recorder.done", x.count ?? 0, { time: dur(x.bar.end - x.bar.start) })}` : t("recorder.rowLabel", { title, pane, state: stateText(x), start: clockTime(x.bar.start), end: clockTime(x.bar.end) }));
    el.replaceChildren(name, time);
    return { bar, end, start, track };
  }

  /** The x of a lane's rail: under its face's middle. */
  const laneRailX = (lane: M.Lane) => 16 + (lane.kind === "admiral" ? 40 : lane.kind === "fleet" ? 28 : 20) / 2;

  /** The end label: the duration and the words, the chips, and the result chip. */
  function drawEnd(n: Node, x: M.Row, now: number) {
    const words: [string, string][] = [];
    const span = x.bar.end - x.bar.start;
    if (x.kind === "fold") words.push(["rec-words", tn("recorder.done", x.count ?? 0, { time: dur(span) })]);
    else if (x.kind === "request" || x.kind === "handoff" || x.kind === "inbound") {
      const w = [dur(span)];
      if (x.reported) w.unshift(t("recorder.reportedOf", { count: x.reported.count, total: x.reported.total }));
      words.push(["rec-words", w.join(" · ")]);
    } else if (x.band) words.push(["rec-words w", [...waitWords(x), dur(now - x.bar.start)].join(" · ")]);
    else if (x.bar.kind === "working") words.push(["rec-words g", [t("state.working"), dur(span), ...(x.stalled ? [t("recorder.stalled")] : [])].join(" · ")]);
    else words.push(["rec-words", dur(span)]);
    for (const c of x.chips) words.push([`rec-tag c-${c}`, chipWord[c]()]);
    const commit = x.commit && x.kind !== "fold" ? x.commit : null;
    const result = x.result && x.kind !== "fold";
    // Only a changed label is built again: an unchanged tick keeps the nodes and their width.
    const sig = JSON.stringify([words, commit, result]);
    if (sig === n.endSig) return;
    n.endSig = sig;
    n.endW = undefined;
    const parts: HTMLElement[] = words.map(([cls, text]) => h("span", cls, text));
    if (commit) parts.push(commitChip(commit));
    if (result) {
      const b = h("button", "rec-result");
      b.type = "button";
      b.tabIndex = -1;
      b.innerHTML = RESULT_ICON;
      b.title = t("ledger.openResult");
      b.setAttribute("aria-label", t("ledger.openResult"));
      b.dataset.result = x.r.uid;
      parts.push(b);
    }
    n.end.replaceChildren(...parts);
  }

  /** The commit chip: the first 7 characters of the ref, the whole ref as its title. */
  function commitChip(ref: string): HTMLElement {
    const c = h("span", "rec-tag rec-commit", ref.slice(0, 7));
    c.title = ref;
    return c;
  }

  // ---- Drawing ----

  /** Rebuilds the lanes when the data changed, then draws. `force`: rebuild anyway. */
  function draw(force = false) {
    if (!shown || dragging) return;
    const now = Date.now();
    const sig = signature();
    if (force || sig !== dataSig) {
      dataSig = sig;
      rebuild(now);
      layout();
      nodes.forEach((n) => (n.sig = ""));
      sigs.clear();
      drawLines(now);
    } else if (win.follow && now - lastTimeDraw >= M.tickEvery(win.len)) drawLines(now);
  }

  /**
   * Draws the lines in view and the timeline at `now`. `margin`: px past each
   * edge of the timeline that bars still draw to, so a navigator drag can move
   * them as one transform.
   */
  function drawLines(now: number, margin = 0) {
    lastTimeDraw = now;
    grown(now);
    root.classList.toggle("narrow", narrow());
    root.classList.toggle("stacked", stacked());
    root.style.setProperty("--name-w", `${nameW()}px`);
    const top = scroll.scrollTop;
    const vh = scroll.clientHeight || 800;
    const keep = new Set<string>();
    const { start, end } = M.range(win, now);
    const tw = timeW();
    const x = (ms: number) => ((ms - start) / (end - start)) * tw;
    const least = M.minBar(end - start);
    const placed: Node[] = [];
    if (!margin) {
      flowRows = [];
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
        n = { el, sig: "", bar: h("div"), end: h("div"), start: h("div") };
        nodes.set(l.key, n);
        body.append(el);
      }
      // A line's signature changes only with the data, the zoom or the width: it is worked out once per rebuild.
      let sig = sigs.get(l.key);
      if (sig === undefined) {
        sig = l.kind === "host" ? JSON.stringify(["host", l.key, z()]) : l.kind === "lane" ? laneSig(l) : rowSig(l, i);
        sigs.set(l.key, sig);
      }
      if (sig !== n.sig) {
        n.sig = sig;
        if (l.kind === "host") drawHost(n.el, l);
        else if (l.kind === "lane") drawLane(n.el, l);
        else Object.assign(n, drawRow(n.el, l, i), { endSig: undefined, startW: undefined });
      }
      n.el.style.top = `${tops[i]}px`;
      n.el.style.height = `${heights[i]}px`;
      n.el.classList.toggle("lit", l.key === lit);
      n.el.classList.toggle("dim", !!matched && !matched.has(l.key));
      setAttr(n.el, "aria-selected", String(l.key === lit));
      if (l.kind === "row" && placeBar(n, l.row, x, least, tw, now, margin)) placed.push(n);
      if (l.kind === "row" && !margin) flowRows.push({ n, row: l.row });
    }
    // An end label that would run past the window's edge goes before the bar; with no room there, after it, cut at
    // the edge; with no room at all, inside it. Its width is read once after it changes, in one pass, so the rows
    // cost one layout and not one each. scrollWidth: a cut label keeps its full width.
    if (!margin) {
      for (const n of placed) {
        if (n.endW === undefined) n.endW = n.end.scrollWidth - (n.end.classList.contains("inside") ? 6 * z() : 0);
        if (n.startW === undefined) n.startW = n.start.hidden ? 0 : n.start.offsetWidth;
      }
      placeLabels(placed, tw);
    } else for (const n of placed) n.end.classList.remove("before");
    for (const [k, n] of nodes) {
      if (keep.has(k)) continue;
      n.el.remove();
      nodes.delete(k);
    }
    drawAxis(start, end, tw, now, x, margin);
    drawNav(now);
    drawSide(now);
  }

  /** Where each end label and "sent ×N" go, from the widths read before: it reads no layout. */
  function placeLabels(placed: Node[], tw: number) {
      for (const n of placed) {
        if (n.endW === undefined || n.startW === undefined) continue;
        const fits = n.x1! + n.endW! <= tw;
        // Before the bar, so the label does not cover it, and before "sent ×N" when that shows.
        const at = n.x0! - n.startW!;
        const before = !fits && at - n.endW! >= 0;
        const room = tw - n.x1!;
        const cut = !fits && !before && room >= 80 * z();
        n.end.classList.toggle("before", before);
        n.end.classList.toggle("cut", cut);
        n.end.classList.toggle("inside", !fits && !before && !cut);
        n.end.style.maxWidth = cut ? `${room}px` : "";
        n.end.style.left = `${before ? at : n.x1}px`;
        // "sent ×N" stays in the window: at its left edge, over the bar's start, when the bar starts closer.
        const over = !n.start.hidden && at < 0;
        n.start.classList.toggle("over", over);
        if (!n.start.hidden) n.start.style.left = `${over ? n.startW! : n.x0}px`;
      }
  }

  // ---- The flow: each frame between draws ----

  /** The rows of the last draw, with the timeline's and the strip's width then. */
  let flowRows: { n: Node; row: M.Row }[] = [];
  let flowTw = 1;
  let flowStrip = 1;

  /**
   * A following window moves on every frame: the scale eases and now walks
   * right. Only the positions of the drawn bars, labels, ticks and the now
   * line change: no row is built again and no layout is read. The words and
   * the rows change on the draw each second.
   */
  function flow(now: number) {
    grown(now);
    const { start, end } = M.range(win, now);
    const tw = flowTw;
    const x = (ms: number) => ((ms - start) / (end - start)) * tw;
    const least = M.minBar(end - start);
    const placed: Node[] = [];
    for (const { n, row } of flowRows) if (positionBar(n, row, x, least, tw, now, 0)) placed.push(n);
    placeLabels(placed, tw);
    drawAxis(start, end, tw, now, x);
    drawNav(now, flowStrip);
  }
  let flowing = 0;
  const frame = () => {
    flowing = 0;
    if (!shown) return;
    if (win.follow && !dragging && flowRows.length + lines.length) flow(Date.now());
    flowing = requestAnimationFrame(frame);
  };

  /** A bar and its end label at the window's scale. A bar clips at the window's edges; its label stays at the visible end. */
  function placeBar(n: Node, row: M.Row, x: (ms: number) => number, least: number, tw: number, now: number, margin: number): boolean {
    if (!positionBar(n, row, x, least, tw, now, margin)) return false;
    const b = row.bar;
    const endAt = row.r.state === "done" || row.kind === "fold" || row.r.closed_at ? b.end : now;
    drawEnd(n, { ...row, bar: { ...b, end: endAt } }, now);
    return true;
  }

  /** A bar's place and width, and where its labels start: it writes positions only. */
  function positionBar(n: Node, row: M.Row, x: (ms: number) => number, least: number, tw: number, now: number, margin: number): boolean {
    const b = row.bar;
    const endAt = row.r.state === "done" || row.kind === "fold" || row.r.closed_at ? b.end : now;
    let x0 = x(b.start);
    let x1 = Math.max(x(endAt), x0 + (row.kind === "request" || row.kind === "handoff" || row.kind === "inbound" ? 1 : least));
    const off = x1 < -margin || x0 > tw + margin;
    n.bar.hidden = off;
    n.end.hidden = off;
    if (off) return false;
    x0 = Math.max(-margin, x0);
    x1 = Math.min(tw + margin, x1);
    n.x0 = x0;
    n.x1 = x1;
    n.bar.style.left = `${x0}px`;
    n.bar.style.width = `${Math.max(1, x1 - x0)}px`;
    n.end.style.left = `${x1}px`;
    if (!n.start.hidden) n.start.style.left = `${x0}px`;
    return true;
  }

  const axisLabels = new Map<number, HTMLElement>();
  function drawAxis(start: number, end: number, tw: number, now: number, x: (ms: number) => number, margin = 0) {
    const step = M.tickStep(end - start);
    const span = end - start;
    const pad = (margin / tw) * span;
    const at = M.ticks(start - pad, end + pad, step, zoneOffset(start));
    const nx = x(now);
    const seen = new Set<number>();
    for (const ms of at) {
      const px = x(ms);
      if (px < -margin || px > tw + margin) continue;
      seen.add(ms);
      let el = axisLabels.get(ms);
      if (!el) {
        el = h("span", "rec-tick");
        axisLabels.set(ms, el);
        axisTrack.append(el);
      }
      setText(el, axisTime(ms, step < 60000));
      el.style.left = `${px}px`;
      // A label next to the now line hides.
      el.hidden = Math.abs(px - nx) < 44 * z();
    }
    for (const [ms, el] of axisLabels) {
      if (seen.has(ms)) continue;
      el.remove();
      axisLabels.delete(ms);
    }
    const nowShown = nx >= 0 && nx <= tw;
    nowLine.hidden = !nowShown;
    nowLine.style.left = `${nameW() + nx}px`;
    const nowLabel = axisTrack.querySelector<HTMLElement>(".rec-tick.now") ?? axisTrack.appendChild(h("span", "rec-tick now"));
    nowLabel.hidden = !nowShown;
    setText(nowLabel, clockTime(now));
    nowLabel.style.left = `${nx}px`;
  }

  // ---- Needs you and Results ----

  needsList.setAttribute("role", "list");
  resultsList.setAttribute("role", "list");
  needsList.setAttribute("aria-label", t("skippers.wordNeeds"));
  resultsList.setAttribute("aria-label", t("recorder.results"));

  /** The outcome's word on a Results strip. */
  const outcomeWord = (x: M.Row) =>
    x.r.outcome === "failed" ? t("recorder.failed") : x.r.outcome === "interrupted" ? t("recorder.interrupted") : x.r.outcome === "unobserved" ? t("recorder.unobserved") : t("state.done");

  /** Needs you and Results. A strip and its row in the lanes are one item: the light shows on both. */
  function drawSide(now: number) {
    const ages = needs.map((x) => {
      const at = waits.get(x.key);
      return at == null ? null : dur(now - at);
    });
    const sig = JSON.stringify([
      needs.map((x) => [x.key, x.st, x.wait, x.pane ? [paneText(x.pane), x.pane.session ? agentIconKey(x.pane.session) : null] : null, titleOf(x.r), x.lane]),
      ages, results.map((x) => [x.key, x.r.updated_at, x.r.outcome, x.commit, titleOf(x.r), x.lane]), lit, z(), clockTime(0),
    ]);
    if (sig === sideSig) return;
    sideSig = sig;
    needsHead.replaceChildren(h("span", "", t("skippers.wordNeeds")), ...(needs.length ? [h("span", "rec-side-count", String(needs.length))] : []));
    needsList.replaceChildren(...needs.map((x, i) => needStrip(x, ages[i])));
    resultsHead.replaceChildren(h("span", "", t("recorder.results")), ...(results.length ? [h("span", "rec-side-count", String(results.length))] : []));
    resultsList.replaceChildren(...results.map(resultStrip));
  }

  /** The owner's face at a project Skipper's size: Admiral for `grand`. */
  const ownerFace = (x: M.Row) => face(x.lane === "grand" ? null : x.lane, 20, false);

  function sideItem(x: M.Row, cls: string): HTMLElement {
    const el = h("div", `rec-item ${cls}` + (x.key === lit ? " lit" : ""));
    el.dataset.key = x.key;
    el.setAttribute("role", "listitem");
    return el;
  }

  /** A Needs you strip: the owner's face, the title, the pane's agent mark, the wait words and the wait's age. */
  function needStrip(x: M.Row, age: string | null): HTMLElement {
    const el = sideItem(x, "rec-need");
    const top = h("div", "rec-item-line");
    top.append(h("span", "rec-item-title", titleOf(x.r)));
    if (x.pane?.session) top.append(agentIcon(x.pane.session, 12));
    const words = [...waitWords(x), ...(age ? [age] : [])].join(" · ");
    el.append(ownerFace(x), top, h("div", "rec-item-line rec-item-words", words));
    el.setAttribute("aria-label", `${titleOf(x.r)}, ${words}`);
    return el;
  }

  /** A Results strip: the title, the outcome, the commit chip, the time, and the result chip. */
  function resultStrip(x: M.Row): HTMLElement {
    const el = sideItem(x, "rec-res" + (x.r.outcome === "failed" ? " failed" : ""));
    const top = h("div", "rec-item-line");
    top.append(h("span", "rec-item-title", titleOf(x.r)));
    const b = h("button", "rec-result");
    b.type = "button";
    b.tabIndex = -1;
    b.innerHTML = RESULT_ICON;
    b.title = t("ledger.openResult");
    b.setAttribute("aria-label", t("ledger.openResult"));
    top.append(b);
    const low = h("div", "rec-item-line rec-item-words");
    low.append(h("span", "rec-item-outcome", outcomeWord(x)));
    if (x.commit) low.append(commitChip(x.commit));
    low.append(h("span", "rec-item-at", clockTime(Date.parse(x.r.updated_at))));
    el.append(ownerFace(x), top, low);
    el.setAttribute("aria-label", `${titleOf(x.r)}, ${outcomeWord(x)}${x.commit ? `, ${x.commit.slice(0, 7)}` : ""}, ${clockTime(Date.parse(x.r.updated_at))}`);
    return el;
  }

  side.addEventListener("mousedown", (e) => e.preventDefault());
  side.addEventListener("click", (e) => {
    const el = (e.target as HTMLElement).closest<HTMLElement>(".rec-item");
    if (!el?.dataset.key) return;
    dom.focusBoard();
    const x = [...needs, ...results].find((r) => r.key === el.dataset.key);
    if (!x) return;
    lightRow(x);
    if ((e.target as HTMLElement).closest(".rec-result")) act(true, false, "result");
  });

  /** A growing window takes its start and length from now: from the first work today, or from the reach. */
  function grown(now: number): M.Win {
    if (!win.grow) {
      easedStart = null;
      return win;
    }
    // With no rows yet, it starts at now. A new start (the first row comes a moment after its send) is eased
    // in over about 300 ms, so the now line glides there and does not jump.
    const target = noRows ? now : win.grow === "all" ? reachStart : todayStart;
    if (easedStart === null || noRows) easedStart = target;
    else easedStart += (target - easedStart) * Math.min(1, (now - easedAt) / 300);
    easedAt = now;
    win = M.regrow(win, now, easedStart);
    return win;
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
    grown(now);
    const { s, e } = navSpan(now);
    const px = (ms: number) => ((ms - s) / (e - s)) * w;
    const sig = JSON.stringify([dataSig.length, ledgerRows().length, Math.round(s / 1000), Math.round(e / 10000), w]);
    if (sig !== tickSig) {
      tickSig = sig;
      const xs = new Set(ledgerRows().map((r) => Math.round(px(Date.parse(r.sent_at)))).filter((v) => !Number.isNaN(v)));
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
    const text = t("recorder.window", { start: clockTime(start), end: clockTime(at), span: dur(win.grow ? now - start : win.len) });
    setText(label, text);
    setAttr(box, "aria-valuetext", win.follow ? t("recorder.following", { window: text }) : text);
    setAttr(box, "aria-valuemin", String(Math.round(s / 1000)));
    setAttr(box, "aria-valuemax", String(Math.round(now / 1000)));
    setAttr(box, "aria-valuenow", String(Math.round(at / 1000)));
    const on = M.presetOf(win);
    for (const [p, b] of presetBtns) {
      b.classList.toggle("on", p === on);
      setAttr(b, "aria-pressed", String(p === on));
    }
  }

  /** A new window. A window that follows again puts the person's run folds back to the live rule. */
  function setWin(next: M.Win) {
    const refollow = next.follow && !win.follow;
    win = next;
    if (refollow && folds.runs.size) {
      folds.runs.clear();
      draw(true);
      return;
    }
    drawLines(Date.now());
  }

  /** The pointer on the strip: drag the box to pan, a handle to move that end, elsewhere to pick a range; a click centers there. */
  strip.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const now = Date.now();
    grown(now);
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
    let moved = false;
    dragging = true;
    strip.setPointerCapture(e.pointerId);
    const tw = timeW();
    const move = (ev: PointerEvent) => {
      if (!moved && Math.abs(ev.clientX - x0) < 3) return;
      if (!moved) {
        // The drag's first move: one draw with room past both edges, then only a transform until the drag ends.
        drawLines(now, 2 * tw);
        root.classList.add("dragging");
      }
      moved = true;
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
        if (!n.track) continue;
        n.track.style.transform = tf;
        n.end.style.scale = un;
        n.start.style.scale = un;
      }
      axisTrack.style.transform = tf;
      for (const el of axisTrack.children) (el as HTMLElement).style.scale = un;
      nowLine.style.translate = `${nowAt(to) - nowAt(from)}px 0`;
      drawNav(now, w);
    };
    const up = (ev: PointerEvent) => {
      strip.removeEventListener("pointermove", move);
      strip.removeEventListener("pointerup", up);
      strip.removeEventListener("pointercancel", up);
      dragging = false;
      root.classList.remove("dragging");
      for (const n of nodes.values()) {
        if (!n.track) continue;
        n.track.style.transform = "";
        n.end.style.scale = "";
        n.start.style.scale = "";
      }
      axisTrack.style.transform = "";
      for (const el of axisTrack.children) (el as HTMLElement).style.scale = "";
      nowLine.style.translate = "";
      if (!moved && !onBox && ev.type === "pointerup") {
        // A click outside the box: the window centers there, with the same length.
        win = M.settle({ len: win.len, at: t0 + win.len / 2, follow: false }, now, reachStart);
      }
      const refollow = win.follow && folds.runs.size;
      if (refollow) folds.runs.clear();
      draw(true);
    };
    strip.addEventListener("pointermove", move);
    strip.addEventListener("pointerup", up);
    strip.addEventListener("pointercancel", up);
  });
  strip.addEventListener("dblclick", () => setWin(M.preset("all", win, Date.now(), reachStart)));

  // ---- Rows: the pointer ----

  scroll.addEventListener("scroll", () => requestAnimationFrame(() => shown && drawLines(Date.now())));
  body.addEventListener("click", (e) => {
    const el = (e.target as HTMLElement).closest<HTMLElement>(".rec-line");
    if (!el?.dataset.key) return;
    dom.focusBoard();
    lightKey(el.dataset.key, false);
    const res = (e.target as HTMLElement).closest<HTMLElement>(".rec-result");
    if (res) return act(true, false, "result");
    if ((e.target as HTMLElement).closest(".rec-chip")) return act(true, false, "pane");
    const l = lines.find((x) => x.key === el.dataset.key);
    if (l?.kind === "host") return;
    if (l && (l.kind === "lane" || l.row.kind === "fold")) return toggleFold(l);
    act(false, false);
  });

  // ---- The light, folds and acts ----

  function lightKey(key: string | null, scrollTo = true) {
    lit = key;
    const i = lines.findIndex((l) => l.key === key);
    if (i >= 0 && scrollTo) {
      const top = scroll.scrollTop;
      const vh = scroll.clientHeight - (head.offsetHeight || 0);
      if (tops[i] < top) scroll.scrollTop = tops[i];
      else if (tops[i] + heights[i] > top + vh) scroll.scrollTop = tops[i] + heights[i] - vh;
    }
    drawLines(Date.now());
  }

  /** Lights the line above or below. A Host block's head is not a stop. */
  function step(dir: 1 | -1) {
    const stops = lines.filter((l) => l.kind !== "host");
    if (!stops.length) return;
    const i = stops.findIndex((l) => l.key === lit);
    const n = i < 0 ? (dir > 0 ? 0 : stops.length - 1) : Math.min(stops.length - 1, Math.max(0, i + dir));
    lightKey(stops[n].key);
  }

  function toggleFold(l: M.Line) {
    if (l.kind === "host") return;
    if (l.kind === "lane") {
      if (!l.lane.rows.length) return;
      folds.lanes.set(M.laneKey(l.lane), l.folded);
    } else if (l.row.kind === "fold") folds.runs.add(l.row.run);
    else if (l.row.finished && folds.runs.has(l.row.run)) {
      folds.runs.delete(l.row.run);
      lit = `fold:${M.laneKey(l.lane)}:${l.row.run}`;
    } else return;
    draw(true);
  }

  /** The Ledger's act for the lit line: its click, or with `alt` its icon. `prefer`: the pointer's part. */
  function act(alt: boolean, max: boolean, prefer?: "pane" | "result") {
    const l = lines.find((x) => x.key === lit);
    if (!l || l.kind === "host") return;
    const hst = framed ? hostsNow.get(l.kind === "lane" ? l.lane.host : l.row.host) : undefined;
    if (!hst) return actIn(l, alt, max, prefer);
    if (!hst.up) return;
    // A pane of another Host opens once its Host is on the page.
    const go = hst.within(() => actIn(l, alt, max, prefer, true));
    if (go) {
      hst.focus();
      go();
    }
  }

  /** The act for line `l` in its Host. `later`: answer it as a function to run once the Host is on the page. */
  function actIn(l: Exclude<M.Line, { kind: "host" }>, alt: boolean, max: boolean, prefer?: "pane" | "result", later = false): (() => void) | void {
    const run = (tg: Target | null, mx: boolean) => {
      if (!tg) return;
      if (!later) return runTarget(tg, mx);
      return () => runTarget(tg, mx);
    };
    if (l.kind === "lane") {
      const s = l.lane.session;
      return run(s && s.state !== "done" ? { skipper: s } as Target : null, max);
    }
    const x = l.row;
    if (prefer === "result" && x.result) return run({ result: x.r }, max);
    if (prefer === "pane" && x.look?.pane && x.look.st !== "gone") return run({ pane: x.look.pane }, max);
    if (x.kind === "request" || x.kind === "fold") {
      // A plan row's click opens plan.md, as in the Ledger; a lone hand-off's acts as its row.
      if (x.look && x.r.kind === "handoff") return run(pick(taskTargets(x.look, x.finished), alt, max), max);
      return run(x.result ? { result: x.r } : null, max);
    }
    if (!x.look) return;
    return run(pick(taskTargets(x.look, x.finished), alt, max), max);
  }

  /** Maximize goes to the pane when the row has one. */
  function pick(tg: { click: Target | null; icon: Target | null }, alt: boolean, max: boolean): Target | null {
    if (max) return [tg.click, tg.icon].find((x) => x && "pane" in x) ?? null;
    return alt ? tg.icon : tg.click;
  }

  function runTarget(tg: Target, max: boolean) {
    if ("result" in tg) {
      const r: Entry = tg.result;
      closeMission();
      openLedgerResult(r.uid, titleOf(r), r.hostId);
      return;
    }
    closeMission("pane" in tg ? tg.pane.id : tg.skipper.id, max);
  }

  /** The next row whose state needs the person, in the Ledger's order: most urgent first, then send order. */
  function nextWaiting() {
    if (!needs.length) return;
    const i = needs.findIndex((x) => x.key === lit);
    lightRow(needs[(i + 1) % needs.length]);
  }

  /** Lights a row of the lanes, and opens its lane and run when a fold hides it. */
  function lightRow(x: M.Row) {
    if (!lines.some((l) => l.key === x.key)) {
      folds.lanes.set(M.laneKey({ host: x.host, owner: x.lane }), true);
      folds.runs.add(x.run);
      dataSig = signature();
      rebuild(Date.now());
      layout();
      nodes.forEach((n) => (n.sig = ""));
      sigs.clear();
    }
    lightKey(x.key);
  }

  /** Runs a board command on the Recorder. `false`: not the Recorder's command. */
  function runCommand(cmd: BoardCommand): boolean {
    const now = Date.now();
    const len = grown(now).len;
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
      // End: to now, following, which grows from the start again.
      case "end": setWin(M.growing(win.grow ?? "today")); return true;
      case "go": act(false, false); return true;
      case "go-alt": act(true, false); return true;
      case "go-max": act(false, true); return true;
      case "space": {
        const l = lines.find((x) => x.key === lit);
        if (l) toggleFold(l);
        return true;
      }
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
    /** Shows the Recorder, following, with the folds of the live rule. `focus`: the session to light. */
    show(focus: string | null) {
      shown = true;
      root.hidden = false;
      if (!win.grow) win = M.lastN(win.len, Date.now());
      if (!flowing) flowing = requestAnimationFrame(frame);
      dataSig = "";
      // Each open starts its wait ages again: a wait found on open shows no age.
      waits = new Map();
      opening = true;
      draw(true);
      if (focus) {
        const l = lines.find((x) => x.kind === "row" && x.row.pane?.id === focus);
        if (l) lightKey(l.key);
      }
      const first = lines.find((l) => l.kind !== "host");
      if (!lit && first) lightKey(first.key);
    },
    hide() {
      shown = false;
      root.hidden = true;
      cancelAnimationFrame(flowing);
      flowing = 0;
    },
    /** The board closed: the person's folds go. */
    reset() {
      folds = { lanes: new Map(), runs: new Set() };
      lit = null;
      flowRows = [];
      for (const n of nodes.values()) n.el.remove();
      nodes.clear();
      dataSig = "";
      waits = new Map();
      opening = true;
    },
  };
}
