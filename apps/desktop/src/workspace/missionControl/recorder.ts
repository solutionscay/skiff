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

/** The window a first open shows: the last hour. */
const FIRST_LEN = 60 * 60 * 1000;

export function createRecorder(dom: { parent: HTMLElement; search: HTMLInputElement; appZoom: () => number; focusBoard: () => void }) {
  const { parent, search, appZoom } = dom;
  const root = h("div", "rec");
  root.hidden = true;
  const scroll = h("div", "rec-scroll");
  const head = h("div", "rec-head");
  const headName = h("div", "rec-head-name");
  const axis = h("div", "rec-axis");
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
  root.append(scroll, foot);
  parent.append(root);

  const presetBtns = new Map<M.Preset, HTMLButtonElement>();
  for (const p of M.PRESETS) {
    const b = h("button", "rec-preset", p === "today" ? t("recorder.today") : p === "all" ? t("recorder.all") : "");
    b.type = "button";
    b.tabIndex = -1;
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => setWin(M.preset(p, win, Date.now(), reachStart, localMidnight(Date.now()))));
    presets.append(b);
    presetBtns.set(p, b);
  }

  // ---- State ----

  let win: M.Win = M.lastN(FIRST_LEN, Date.now());
  let folds: M.Folds = { lanes: new Map(), runs: new Set() };
  let lanes: M.Lane[] = [];
  let lines: M.Line[] = [];
  let tops: number[] = [];
  let heights: number[] = [];
  let reachStart = Date.now() - FIRST_LEN;
  let lit: string | null = null;
  let dataSig = "";
  let lastTimeDraw = 0;
  let dragging = false;
  let shown = false;
  const nodes = new Map<string, { el: HTMLElement; sig: string; bar: HTMLElement; end: HTMLElement; endSig?: string }>();
  let matched: Set<string> | null = null;

  const z = () => appZoom();
  const narrow = () => root.clientWidth > 0 && root.clientWidth < 600 * z();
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

  function seeds(): M.LaneSeed[] {
    const all = [...sessions.values()];
    const live = (scope: string) => all.find((s) => s.skipper === scope && s.state !== "done") ?? null;
    const out: M.LaneSeed[] = [{ owner: "grand", kind: "admiral", name: skiffAgentName(), session: all.find((s) => s.coordinator && s.state !== "done") ?? null }];
    for (const sec of treeSections(false)) {
      if (sec.fleet) out.push({ owner: `fleet:${sec.fleet}`, kind: "fleet", name: sec.fleet, session: live(`fleet:${sec.fleet}`) });
      for (const p of sec.projects) out.push({ owner: p.name, kind: "project", name: p.name, session: live(p.name) });
    }
    return out;
  }

  /** What the lanes show, so an unchanged tick does not rebuild them. */
  function signature(): string {
    const ss = [...sessions.values()].map((s) => [s.id, s.state, s.started_at, s.title, s.foreground_program, s.waiting_cause, s.program_status?.kind, s.program_status?.msg, s.program_status?.stalled, s.skipper, s.coordinator]);
    return JSON.stringify([ledgerRows(), ss, search.value, [...folds.lanes], [...folds.runs], S.projects.map((p) => [p.name, p.fleet])]);
  }

  function rebuild(now: number) {
    lanes = M.buildLanes({ units: units(null), seeds: seeds(), session: (id) => sessions.get(id), now });
    // Lanes with a Skipper that runs, and every lane that owns rows.
    lanes = lanes.filter((l) => l.session || l.rows.length || l.owner === "grand");
    lines = M.visibleLines(lanes, folds);
    const starts = ledgerRows().map((r) => Date.parse(r.sent_at)).filter((x) => !Number.isNaN(x));
    reachStart = starts.length ? Math.min(...starts) : now - win.len;
    const q = search.value.trim();
    matched = q ? new Set(lines.filter((l) => fuzzy(q, matchText(l)) >= 0).map((l) => l.key)) : null;
    if (lit && !lines.some((l) => l.key === lit)) lit = null;
  }

  function matchText(l: M.Line): string {
    if (l.kind === "lane") return l.lane.name;
    const x = l.row;
    return [titleOf(x.r), x.kind === "request" ? x.r.task : "", x.pane ? paneText(x.pane) : "", x.pane?.id ?? "", l.lane.name].join(" ");
  }

  // ---- Layout ----

  function heightOf(l: M.Line): number {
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
    const w = l.lane.session ? skipperStateWord(l.lane.owner) : null;
    return JSON.stringify(["lane", l.lane.owner, l.lane.name, l.lane.session?.id, l.lane.session?.state, w, l.folded, l.lane.rows.length, l.lane.waiting, l.lane.working, z(), narrow()]);
  }

  function drawLane(el: HTMLElement, l: Extract<M.Line, { kind: "lane" }>) {
    const lane = l.lane;
    const px = lane.kind === "admiral" ? 40 : lane.kind === "fleet" ? 28 : 20;
    const still = !lane.session || lane.session.state === "done";
    el.className = `rec-line rec-lane k-${lane.kind}`;
    el.style.setProperty("--face", String(px));
    el.setAttribute("aria-level", "1");
    if (lane.rows.length) el.setAttribute("aria-expanded", String(!l.folded));
    else el.removeAttribute("aria-expanded");
    const name = h("div", "rec-name");
    const word = lane.session ? skipperStateWord(lane.owner) : null;
    name.append(face(lane.kind === "admiral" ? null : lane.owner, px, still), h("span", "rec-lane-name", lane.kind === "admiral" ? skiffAgentName() : lane.name));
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
    el.setAttribute("aria-label", [lane.kind === "admiral" ? skiffAgentName() : lane.name, word?.text ?? ""].filter(Boolean).join(", "));
    el.replaceChildren(name, h("div", "rec-time"));
  }

  function rowSig(l: Extract<M.Line, { kind: "row" }>, i: number): string {
    const x = l.row;
    return JSON.stringify(["row", x.key, x.kind, x.depth, x.st, x.r, x.pane ? [paneText(x.pane), x.pane.session ? agentIconKey(x.pane.session) : null] : null, x.samePane, x.band, x.link, x.rail, rails(i), x.need, x.stalled, x.chips, x.reported, x.result, x.count, x.face, x.wait, x.bar.kind, z(), narrow()]);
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
    el.className = `rec-line rec-row k-${x.kind}` + (x.band ? " band" : "");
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
    const bar = h("div", `rec-bar b-${x.bar.kind}`);
    const end = h("div", "rec-end");
    time.append(bar, end);
    const pane = x.pane ? paneText(x.pane) : r.elsewhere ? t("ledger.elsewhere") : "";
    el.setAttribute("aria-label", x.kind === "fold" ? `${title}, ${tn("recorder.done", x.count ?? 0, { time: dur(x.bar.end - x.bar.start) })}` : t("recorder.rowLabel", { title, pane, state: stateText(x), start: clockTime(x.bar.start), end: clockTime(x.bar.end) }));
    el.replaceChildren(name, time);
    return { bar, end };
  }

  /** The x of a lane's rail: under its face's middle. */
  const laneRailX = (lane: M.Lane) => 16 + (lane.kind === "admiral" ? 40 : lane.kind === "fleet" ? 28 : 20) / 2;

  /** The end label: the duration and the words, the chips, and the result chip. */
  function drawEnd(n: { end: HTMLElement; endSig?: string }, x: M.Row, now: number) {
    const end = n.end;
    const parts: HTMLElement[] = [];
    const span = x.bar.end - x.bar.start;
    if (x.kind === "fold") parts.push(h("span", "rec-words", tn("recorder.done", x.count ?? 0, { time: dur(span) })));
    else if (x.kind === "request" || x.kind === "handoff" || x.kind === "inbound") {
      const words = [dur(span)];
      if (x.reported) words.unshift(t("recorder.reportedOf", { count: x.reported.count, total: x.reported.total }));
      parts.push(h("span", "rec-words", words.join(" · ")));
    } else if (x.band) parts.push(h("span", "rec-words w", [...waitWords(x), dur(now - x.bar.start)].join(" · ")));
    else if (x.bar.kind === "working") parts.push(h("span", "rec-words g", [t("state.working"), dur(span), ...(x.stalled ? [t("recorder.stalled")] : [])].join(" · ")));
    else parts.push(h("span", "rec-words", dur(span)));
    for (const c of x.chips) parts.push(h("span", `rec-tag c-${c}`, chipWord[c]()));
    if (x.result && x.kind !== "fold") {
      const b = h("button", "rec-result");
      b.type = "button";
      b.tabIndex = -1;
      b.innerHTML = RESULT_ICON;
      b.title = t("ledger.openResult");
      b.setAttribute("aria-label", t("ledger.openResult"));
      b.dataset.result = x.r.uid;
      parts.push(b);
    }
    // Only a changed label is built again: an unchanged tick keeps the nodes.
    const sig = parts.map((p) => p.outerHTML).join("");
    if (sig === n.endSig) return;
    n.endSig = sig;
    end.replaceChildren(...parts);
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
      drawLines(now);
    } else if (win.follow && now - lastTimeDraw >= M.tickEvery(win.len)) drawLines(now);
  }

  /** Draws the lines in view and the timeline at `now`. */
  function drawLines(now: number) {
    lastTimeDraw = now;
    root.classList.toggle("narrow", narrow());
    root.style.setProperty("--name-w", `${nameW()}px`);
    const top = scroll.scrollTop;
    const vh = scroll.clientHeight || 800;
    const keep = new Set<string>();
    const { start, end } = M.range(win, now);
    const tw = timeW();
    const x = (ms: number) => ((ms - start) / (end - start)) * tw;
    const least = M.minBar(end - start);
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
        n = { el, sig: "", bar: h("div"), end: h("div") };
        nodes.set(l.key, n);
        body.append(el);
      }
      const sig = l.kind === "lane" ? laneSig(l) : rowSig(l, i);
      if (sig !== n.sig) {
        n.sig = sig;
        if (l.kind === "lane") drawLane(n.el, l);
        else Object.assign(n, drawRow(n.el, l, i), { endSig: undefined });
      }
      n.el.style.top = `${tops[i]}px`;
      n.el.style.height = `${heights[i]}px`;
      n.el.classList.toggle("lit", l.key === lit);
      n.el.classList.toggle("dim", !!matched && !matched.has(l.key));
      setAttr(n.el, "aria-selected", String(l.key === lit));
      if (l.kind === "row") placeBar(n, l.row, x, least, tw, now);
    }
    for (const [k, n] of nodes) {
      if (keep.has(k)) continue;
      n.el.remove();
      nodes.delete(k);
    }
    drawAxis(start, end, tw, now, x);
    drawNav(now);
  }

  /** A bar and its end label at the window's scale. A bar clips at the window's edges; its label stays at the visible end. */
  function placeBar(n: { bar: HTMLElement; end: HTMLElement; endSig?: string }, row: M.Row, x: (ms: number) => number, least: number, tw: number, now: number) {
    const b = row.bar;
    const endAt = row.r.state === "done" || row.kind === "fold" || row.r.closed_at ? b.end : now;
    let x0 = x(b.start);
    let x1 = Math.max(x(endAt), x0 + (row.kind === "request" || row.kind === "handoff" || row.kind === "inbound" ? 1 : least));
    const off = x1 < 0 || x0 > tw;
    n.bar.hidden = off;
    n.end.hidden = off;
    if (off) return;
    x0 = Math.max(0, x0);
    x1 = Math.min(tw, x1);
    n.bar.style.left = `${x0}px`;
    n.bar.style.width = `${Math.max(1, x1 - x0)}px`;
    n.end.style.left = `${x1}px`;
    drawEnd(n, { ...row, bar: { ...b, end: endAt } }, now);
    // A label that would run past the window's edge sits inside it, at the visible end.
    n.end.classList.toggle("inside", x1 + n.end.offsetWidth > tw);
  }

  const axisLabels = new Map<number, HTMLElement>();
  function drawAxis(start: number, end: number, tw: number, now: number, x: (ms: number) => number) {
    const step = M.tickStep(end - start);
    const at = M.ticks(start, end, step, zoneOffset(start));
    const nx = x(now);
    const seen = new Set<number>();
    for (const ms of at) {
      const px = x(ms);
      if (px < 0 || px > tw) continue;
      seen.add(ms);
      let el = axisLabels.get(ms);
      if (!el) {
        el = h("span", "rec-tick");
        axisLabels.set(ms, el);
        axis.append(el);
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
    const nowLabel = axis.querySelector<HTMLElement>(".rec-tick.now") ?? axis.appendChild(h("span", "rec-tick now"));
    nowLabel.hidden = !nowShown;
    setText(nowLabel, clockTime(now));
    nowLabel.style.left = `${nx}px`;
  }

  // ---- The navigator ----

  /** The navigator's span: the reach, and the window when it reaches past it. */
  function navSpan(now: number) {
    const { start, end } = M.range(win, now);
    const s = Math.min(reachStart, start);
    return { s, e: Math.max(now + M.pad(win.len), end) };
  }
  let tickSig = "";
  function drawNav(now: number) {
    const w = strip.clientWidth || 1;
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
    const text = t("recorder.window", { start: clockTime(start), end: clockTime(at), span: dur(win.len) });
    setText(label, text);
    setAttr(box, "aria-valuetext", win.follow ? t("recorder.following", { window: text }) : text);
    setAttr(box, "aria-valuemin", String(Math.round(s / 1000)));
    setAttr(box, "aria-valuemax", String(Math.round(now / 1000)));
    setAttr(box, "aria-valuenow", String(Math.round(at / 1000)));
    const on = M.presetOf(win, now, reachStart, localMidnight(now));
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
    const move = (ev: PointerEvent) => {
      if (!moved && Math.abs(ev.clientX - x0) < 3) return;
      moved = true;
      const t1 = msAt(ev.clientX);
      if (handle?.classList.contains("l")) win = M.between(Math.min(t1, from.end - p0 - M.MIN_LEN), from.end - p0, now, reachStart);
      else if (handle) win = M.between(from.start, Math.max(t1, from.start + M.MIN_LEN), now, reachStart);
      else if (onBox) win = M.pan({ ...win, follow: false, at: from.end - p0 }, t1 - t0, now, reachStart);
      else win = M.between(Math.min(t0, t1), Math.max(t0, t1), now, reachStart);
      drawLines(now);
    };
    const up = (ev: PointerEvent) => {
      strip.removeEventListener("pointermove", move);
      strip.removeEventListener("pointerup", up);
      strip.removeEventListener("pointercancel", up);
      dragging = false;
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
  strip.addEventListener("dblclick", () => setWin(M.preset("all", win, Date.now(), reachStart, localMidnight(Date.now()))));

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

  function step(dir: 1 | -1) {
    if (!lines.length) return;
    const i = lines.findIndex((l) => l.key === lit);
    const n = i < 0 ? (dir > 0 ? 0 : lines.length - 1) : Math.min(lines.length - 1, Math.max(0, i + dir));
    lightKey(lines[n].key);
  }

  function toggleFold(l: M.Line) {
    if (l.kind === "lane") {
      if (!l.lane.rows.length) return;
      folds.lanes.set(l.lane.owner, l.folded);
    } else if (l.row.kind === "fold") folds.runs.add(l.row.run);
    else if (l.row.finished && folds.runs.has(l.row.run)) {
      folds.runs.delete(l.row.run);
      lit = `fold:${l.lane.owner}:${l.row.run}`;
    } else return;
    draw(true);
  }

  /** The Ledger's act for the lit line: its click, or with `alt` its icon. `prefer`: the pointer's part. */
  function act(alt: boolean, max: boolean, prefer?: "pane" | "result") {
    const l = lines.find((x) => x.key === lit);
    if (!l) return;
    if (l.kind === "lane") {
      const s = l.lane.session;
      if (s && s.state !== "done") closeMission(s.id, max);
      return;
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
    run(pick(taskTargets(x.look, x.finished), alt, max), max);
  }

  /** Maximize goes to the pane when the row has one. */
  function pick(tg: { click: Target | null; icon: Target | null }, alt: boolean, max: boolean): Target | null {
    if (max) return [tg.click, tg.icon].find((x) => x && "pane" in x) ?? null;
    return alt ? tg.icon : tg.click;
  }

  function run(tg: Target | null, max: boolean) {
    if (!tg) return;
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
    const order = ["approval", "blocked", "interrupted", "gone", "exited"];
    const waits = lanes.flatMap((l) => l.rows).filter((x) => x.kind === "task" && x.band)
      .sort((a, b) => order.indexOf(a.st) - order.indexOf(b.st) || a.r.id - b.r.id);
    if (!waits.length) return;
    const i = waits.findIndex((x) => x.key === lit);
    const next = waits[(i + 1) % waits.length];
    // Open its lane and run when a fold hides it.
    if (!lines.some((l) => l.key === next.key)) {
      folds.lanes.set(next.lane, true);
      folds.runs.add(next.run);
      rebuild(Date.now());
      layout();
    }
    lightKey(next.key);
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
      case "end": setWin(M.lastN(len, now)); return true;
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
      win = M.lastN(win.len, Date.now());
      dataSig = "";
      draw(true);
      if (focus) {
        const l = lines.find((x) => x.kind === "row" && x.row.pane?.id === focus);
        if (l) lightKey(l.key);
      }
      if (!lit && lines.length) lightKey(lines[0].key);
    },
    hide() {
      shown = false;
      root.hidden = true;
    },
    /** The board closed: the person's folds go. */
    reset() {
      folds = { lanes: new Map(), runs: new Set() };
      lit = null;
      for (const n of nodes.values()) n.el.remove();
      nodes.clear();
      dataSig = "";
    },
  };
}
