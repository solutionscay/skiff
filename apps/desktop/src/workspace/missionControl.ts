/**
 * Mission control (#88): each Host's crew as a picture over the whole window.
 * Admiral stands on top, a column for each Skipper, its agents under it as
 * little terminals. A fleet is one ground behind its columns. The lines come
 * from the crew and from the ledger: Admiral to a Skipper (a hand-off), a
 * Skipper to a pane (a task). A line takes its child's state color; what needs
 * you is amber and what failed is red, up to Admiral.
 *
 * Crew | Recorder at the right of the search (#306): Crew is this picture; the
 * Recorder (missionControl/recorder.ts) puts one lane for each session, with
 * its states from the Host's session log, on a time axis. The choice is stored in `[appearance] mission_view`, so the board
 * opens on the last one, also after a restart. With none stored: Crew. The
 * focus mode key switches them. While one view shows, the other does no work.
 * Ctrl+Shift+P searches the cards and dims the rest. The search stays until
 * Esc clears it, so a close and an open keep it.
 *
 * The layout (missionControl/grid.ts) comes from the data, in the sidebar's
 * order, and from the board's size: it fills the width, folds working agents
 * to one line when the height does not hold them, and then scrolls. The Hosts
 * stand one under the other and share the height. Nothing is dragged. Drag or
 * the wheel scrolls, Ctrl+wheel zooms at the pointer, Home shows all of it. A
 * click on a column's own name lights its first card. The panel's fold
 * persists on this computer, per Host.
 *
 * The panel under the canvas shows the lit card: its last 12 screen lines,
 * read-only text from skiffd, its task, or a Skipper's hand-offs. One read a
 * second, for the lit card only. Ctrl+Alt+Shift+L folds it to a rail.
 *
 * The keys: an arrow lights the nearest card that way, Enter goes to the lit
 * session. A click goes too. Ctrl+Shift+A or Esc closes. This file is the
 * board. missionMotion.ts opens and closes it.
 */

import { step, viewOpened } from "../diagnostics/stalls";
import { tabIcon } from "../ui/tabIcons";
import { invoke, invokeAt, pageRoute, routeOf, withinHost } from "../platform/invoke";

import type { Project, SessionInfo } from "../platform/types";
import { keyLabel } from "../app/keys";
import { hostCan } from "../app/hostCaps";
import { hostName, hostPrefix } from "../app/hosts";
import { skiffAgentName, skiffAgentSession, watcherFailed } from "../app/skiffAgent";
import { S, sessions } from "../app/state";
import { h } from "../ui/dom";
import { type Entry, ledgerRows, ledgerTitle } from "./ledger";
import { generation as ledgerGeneration } from "./ledgerStore";
import { agentKind } from "../appearance/agentIcon";
import { agentName, fuzzy, taskTitle } from "./model";
import { sessionsOf } from "./layout";
import { childrenNote, reported, statusNote } from "./programStatus";
import * as G from "./missionLayout";
import { worktreeLines } from "./sidebarLines";
import { treeSections } from "./tree";
import { language, t, tn } from "../i18n";
import { clockTime } from "../i18n/time";
import { matchText, sinceAt, sinceText } from "./missionControl/model";
import { createFaces } from "./missionControl/faces";
import { clearEdges, drawEdges, type Edge, mountEdges } from "./missionControl/edges";
import { focusConnection, orderedConnections, titleOfHost, type Connection } from "../app/connections";
import { hostIcon } from "../app/hostsPanel";
import { hostCounts, liveRoute } from "../app/attention";
import { closeMission } from "./missionMotion";
import { failed, indexLedger, type LedgerIndex } from "./missionControl/state";
import { createPersistence } from "./missionControl/persistence";
import { createRenderer } from "./missionControl/render";
import { createPanel } from "./missionControl/panel";
import { createRecorder, type RecHost } from "./missionControl/recorder";
import { faceSig } from "./skipperFace";
import type { SessionLog } from "./missionControl/recorderModel";
import { attachPointer, createNavigation, createKeyboard, type Pan } from "./missionControl/interact";

/** How often the open board reads the graph and the lit screen again. */
const TICK = 1000;
/** The key of the Other cluster: the sessions in no project. */
const OTHER = "project:\u0000other";

const root = h("div", "mission");
root.id = "mission-control";
root.hidden = true;
root.tabIndex = -1;
root.setAttribute("role", "dialog");
root.setAttribute("aria-label", t("cmd.missionControl"));
document.body.appendChild(root);

const fault = h("div", "mission-fault");
fault.hidden = true;
const canvas = h("div", "mission-canvas");
const world = h("div", "mission-world");
const ticks = h("div", "mission-ticks");
mountEdges(ticks);
const zoomBar = h("div", "mission-zoom");
const zoomLevel = h("span", "level");
const zoomBtn = (text: string, title: string, run: () => void) => {
  const b = h("button", "", text);
  b.type = "button";
  b.tabIndex = -1;
  b.title = title;
  b.addEventListener("pointerdown", (e) => e.stopPropagation());
  b.addEventListener("click", run);
  return b;
};
canvas.append(world, ticks, zoomBar);
root.append(fault, canvas);
const createState = () => ({
  lit: null as string | null,
  timer: undefined as number | undefined,
  reading: false,
  paused: false,
  screenFor: null as string | null,
  view: { x: 0, y: 0, z: 1 } as G.View,
  panelOpen: true,
  keptFor: undefined as string | null | undefined,
  m: { g: { admiral: null, fleets: [], projects: [] }, sess: new Map(), projects: new Map(), members: new Map(), rows: new Map(), strs: [], found: null, idx: indexLedger([]) } as Model,
  placed: G.emptyPlaced(),
  cards: new Map<string, HTMLElement>(),
  numbered: [] as string[],
  clusters: new Map<string, HTMLElement>(),
  plans: new Map<string, HTMLElement>(),
  drawnSig: "",
  pan: null as Pan | null,
  pointer: "",
});
const missionState = createState();

export type BoardState = typeof missionState;

const appZoom = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--zoom")) || 1;

// ---- The search, in the app's top bar ----

/**
 * The search, in the app's top bar where the palette field sits; it shows
 * only while the board is open.
 */
const search = h("input", "mission-search");
search.type = "text";
search.autocomplete = "off";
search.spellcheck = false;
search.placeholder = t("mission.search");
search.setAttribute("aria-label", t("mission.search"));
const find = h("label", "tb-cell mission-find");
find.appendChild(search);
document.getElementById("open-switcher")?.after(find);

// ---- Crew | Recorder, at the right of the search ----

type MissionView = "crew" | "recorder";
let view: MissionView = "crew";
const recorder = createRecorder({ parent: root, search, appZoom, focusBoard: () => root.focus(), hosts: recorderHosts });
const tabs = h("div", "mission-views");
tabs.setAttribute("role", "tablist");
tabs.setAttribute("aria-label", t("mission.viewAria"));
const tabFor = new Map<MissionView, HTMLButtonElement>();
for (const [v, key] of [["crew", "mission.viewCrew"], ["recorder", "mission.viewRecorder"]] as const) {
  const b = h("button", "mission-view");
  const word = h("span", "tab-word", t(key));
  word.dataset.w = t(key);
  b.append(tabIcon(v), word);
  b.type = "button";
  b.tabIndex = -1;
  b.setAttribute("role", "tab");
  // The keys stay where they are: on the board or in the search.
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("click", (e) => {
    // Inside the search's label: the click must not go on to the search.
    e.preventDefault();
    setView(v, true);
  });
  tabs.appendChild(b);
  tabFor.set(v, b);
}
find.appendChild(tabs);

/** Shows Crew or the Recorder. `store`: a change by the user, kept in the config. */
function setView(v: MissionView, store = false) {
  if (!root.hidden && v !== view) viewOpened();
  if (store && v !== view) invoke("set_mission_view", { view: v }).catch(console.error);
  view = v;
  for (const [k, b] of tabFor) {
    b.classList.toggle("on", k === v);
    b.setAttribute("aria-selected", String(k === v));
  }
  root.classList.toggle("recording", v === "recorder");
  canvas.hidden = v === "recorder";
  if (root.hidden) return;
  showView();
}

/** Puts the chosen view on the open board, and stops the other. */
function showView() {
  if (view === "recorder") {
    for (const f of frames.values()) f.panel.hidden = true;
    for (const f of frames.values()) f.state.paused = true;
    recorder.show(selected()?.id ?? null);
    draw();
  } else {
    recorder.hide();
    crewOrder = "";
    draw();
    openView();
    light(missionState.lit, false);
  }
}
setView("crew");
/** The session the board opened on, for the Recorder's first light. */
let recorderFocus: string | null = null;

/** The stored view, from `[appearance] mission_view` when the app starts. Only `recorder` shows the Recorder. */
export function restoreView(stored: string | null | undefined) {
  setView(stored === "recorder" ? "recorder" : "crew");
}

/** The focus mode key here: Crew or the Recorder. */
export function toggleView() {
  setView(view === "crew" ? "recorder" : "crew", true);
}

/** A session whose program and shell exited. Only these dim. */
const isDone = (s: SessionInfo) => s.state === "done";

// ---- The model: the graph from the sessions, the projects and the ledger ----

/** A project's sessions in tree order, less its Skipper, which has a card of its own. */
function projectSessions(p: Project | null): SessionInfo[] {
  const seen = new Set<string>();
  const out: SessionInfo[] = [];
  for (const w of p ? p.worktrees : [null]) {
    for (const l of worktreeLines(w)) {
      if (l.pointer || l.group) continue;
      const s = l.session;
      if (!seen.has(s.id) && !s.coordinator && !s.skipper) {
        seen.add(s.id);
        out.push(s);
      }
    }
  }
  return out;
}

interface Str {
  from: string;
  /** The session the string goes to; its card is where it ends. */
  to: string;
  label: string;
  /** The ledger row that ties them. */
  row: Entry;
}

interface Model {
  g: G.Graph;
  /** Every session on the board by id: the cards, the Skippers and Admiral. */
  sess: Map<string, SessionInfo>;
  /** Each cluster's project. Other has none. */
  projects: Map<string, Project | null>;
  /** Each project cluster's sessions. */
  members: Map<string, SessionInfo[]>;
  /** A session's ledger task, for its meta line and its string. */
  rows: Map<string, Entry>;
  strs: Str[];
  /** The sessions the search leaves. `null`: no search. */
  found: Set<string> | null;
  /** The open ledger rows by owner and pane, once per draw, for the windows and the panel. */
  idx: LedgerIndex;
}

/** The Skipper whose rows these are: Admiral for `grand`, else the session with that scope. */
function ownerOf(owner: string, admiral: SessionInfo | null): SessionInfo | null {
  if (owner === "grand") return admiral;
  return [...sessions.values()].find((s) => s.skipper === owner && s.state !== "done") ?? null;
}

function model(allHosts: boolean): Model {
  const admiral = skiffAgentSession() ?? (allHosts ? [...sessions.values()].find(s => s.coordinator && s.state !== "done") ?? null : null);
  const sess = new Map<string, SessionInfo>();
  const projects = new Map<string, Project | null>();
  const members = new Map<string, SessionInfo[]>();
  const rows = new Map<string, Entry>();
  const ledger = hostCan("ledger") ? ledgerRows().filter((r) => r.bucket !== "finished") : [];
  for (const r of ledger) if (r.kind === "task" && r.pane_id) rows.set(r.pane_id, r);
  const q = search.value.trim();
  const prefix = allHosts ? hostPrefix(pageRoute()!.endpoint) + ":" : "";
  const found = q ? new Set<string>() : null;
  if (admiral) sess.set(admiral.id, admiral);

  const cluster = (p: Project | null, skipper: SessionInfo | null): G.GProject => {
    const key = p ? `project:${p.name}` : OTHER;
    // The cards in tree order: the board mirrors the sidebar.
    const list = projectSessions(p);
    projects.set(key, p);
    members.set(key, list);
    for (const s of list) {
      sess.set(s.id, s);
      if (found && fuzzy(q, prefix + matchText(s, p, rows.get(s.id))) >= 0) found.add(s.id);
    }
    if (skipper) sess.set(skipper.id, skipper);
    // A plan heads the cards of its tasks in this cluster.
    const plans: G.GPlan[] = [];
    for (const s of list) {
      const r = rows.get(s.id);
      const plan = r?.parent ? ledger.find((x) => x.uid === r.parent && x.kind === "plan") : null;
      if (!plan || plans.some((pl) => pl.uid === plan.uid)) continue;
      const cards = list.filter((t) => rows.get(t.id)?.parent === plan.uid);
      plans.push({ uid: plan.uid, title: ledgerTitle(plan), cards: cards.map((t) => t.id), done: cards.filter((t) => rows.get(t.id)!.state === "done").length });
    }
    return { key, name: p?.name ?? t("sidebar.other"), skipper: skipper?.id ?? null, cards: list.map((s) => s.id), plans };
  };

  const g: G.Graph = { admiral: admiral?.id ?? null, fleets: [], projects: [] };
  for (const sec of treeSections(allHosts)) {
    if (sec.fleet) {
      const skipper = [...sessions.values()].find((s) => s.skipper === `fleet:${sec.fleet}` && s.state !== "done") ?? null;
      if (skipper) sess.set(skipper.id, skipper);
      g.fleets.push({ key: `fleet:${sec.fleet}`, name: sec.fleet, skipper: skipper?.id ?? null, projects: sec.projects.map((p) => cluster(p, [...sessions.values()].find((s) => s.skipper === p.name && s.state !== "done") ?? null)) });
    } else {
      for (const p of sec.projects) g.projects.push(cluster(p, [...sessions.values()].find((s) => s.skipper === p.name && s.state !== "done") ?? null));
    }
  }
  if (projectSessions(null).length) g.projects.push(cluster(null, null));
  if (found) for (const s of sess.values()) if (s.coordinator || !!s.skipper) if (fuzzy(q, `${prefix}${cardName(s)} ${s.state}`) >= 0) found.add(s.id);

  // The strings. A hand-off ties Admiral to the Skipper it went to; a task ties its owner to its pane.
  // A result the parent reported has no string.
  const strs: Str[] = [];
  for (const r of ledger) {
    if (!r.pane_id || !sess.has(r.pane_id) || (r.state === "done" && r.reported_at)) continue;
    const from = r.kind === "handoff" ? admiral : r.kind === "task" ? ownerOf(r.owner, admiral) : null;
    if (!from || !sess.has(from.id) || from.id === r.pane_id) continue;
    strs.push({ from: from.id, to: r.pane_id, label: r.kind === "handoff" ? ledgerTitle(r) : "", row: r });
  }
  return { g, sess, projects, members, rows, strs, found, idx: indexLedger(ledger) };
}

// ---- Cards and clusters ----

/** A card's name: Admiral's, "Skipper · gesher" for a Skipper, else the session's title. */
const cardName = (s: SessionInfo) => (s.coordinator ? skiffAgentName() : taskTitle(s));
const stateWord = (s: SessionInfo) => t(s.state === "working" ? "state.working" : s.state === "waiting" ? "state.waiting" : s.state === "done" ? "state.done" : "state.idle");

type HostFrame = ReturnType<typeof createFrame>;
const frames = new Map<number, HostFrame>();
const targets = new Map<string, { frame: HostFrame; id: string }>();
let crewOrder = "";
let crewSize = "";
const keyOf = (entry: number, id: string) => JSON.stringify([entry, id]);

function createFrame(c: Connection) {
  const state = createState();
  const key = (id: string) => keyOf(c.entry, id);
  const el = h("section", "mission-host");
  const head = h("header", "mission-host-head");
  const body = h("div", "mission-host-body");
  const items = h("div", "mission-items");
  const strings = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  strings.setAttribute("class", "mission-strings");
  const faces = createFaces(key);
  body.append(strings, faces.faceLayer, items);
  el.append(head, body);
  world.append(el);
  const panel = h("div", "mission-panel");
  root.append(panel);
  const kept = createPersistence(state, () => c.endpoint);
  kept.loadKept();
  const detail = createPanel(state, panel, h("pre", "mission-screen"), {
    ...kept, drawTicks, cardName, stateWord, ownerOf, onToggle: togglePanel,
  });
  const renderer = createRenderer(state, { items, strings }, {
    model: () => model(frames.size > 1), isDone, cardName, faces, key,
    numberOffset: () => missionState.numbered.length,
    dimmed: s => isDone(s) || (!!state.m.found && !state.m.found.has(s.id)),
    lookOf(id) {
      const kids = state.m.strs.filter(x => x.from === id).map(x => state.m.sess.get(x.to)!);
      const child = kids.find(s => s.state === "waiting") ?? kids[0];
      const k = child && state.placed.cards.get(child.id);
      const r = state.placed.cards.get(id)!;
      return k && k.x + k.w / 2 < r.x + r.w / 2 ? -1 : 1;
    },
  });
  return {
    c, state, key, el, head, body, panel, detail, renderer, route: routeOf(c.entry)!, wants: { open: 0, least: 0 }, room: -1,
    projects: null as Project[] | null, themes: null as typeof S.themes | null,
  };
}

function drawHostHead({ c, head }: HostFrame) {
  head.replaceChildren(...hostHeadParts(c));
}

/** A Host frame's head: its icon, name, and its counts or its connection's state. Read inside the Host. */
function hostHeadParts(c: Connection): Node[] {
  const name = titleOfHost(c);
  const status = h("span", "mission-roll");
  if (c.phase === "up") {
    const { waiting } = hostCounts();
    if (waiting) status.append(h("span", "w", tn("mission.wait", waiting)));
  } else {
    status.textContent = t(c.phase === "failed" ? "hosts.needsAttention" : "connect.connecting", { host: name });
  }
  return [hostIcon(c.endpoint !== null), h("span", "name", name), status];
}

/** The Hosts the Recorder draws, in Host order: one block of lanes each, framed as Crew frames them. */
function recorderHosts(): RecHost[] {
  return orderedConnections().map((c) => {
    const route = routeOf(c.entry);
    const within = <T,>(fn: () => T): T => (route ? withinHost(route, fn) : fn());
    return {
      key: String(c.entry), up: c.phase === "up", gen: route?.generation ?? 0, within,
      log(from: number, to: number, minMs: number) {
        if (!within(() => hostCan("session_log"))) return null;
        const tasks = within(() => hostCan("ledger"));
        const args = { from: Math.max(0, Math.floor(from)), to: Math.ceil(to), minMs: Math.max(0, Math.floor(minMs)), tasks };
        return route ? invokeAt<SessionLog>(route, "session_log", args) : invoke<SessionLog>("session_log", args);
      },
      head: () => within(() => hostHeadParts(c)),
      focus() {
        c.folded = false;
        focusConnection(c, false);
      },
    };
  });
}

/** The graph stays in Host coordinates. Only navigation and fit use canvas coordinates. */
function placeFrame(f: HostFrame, { box, dx, dy }: ReturnType<typeof G.hostFrameLayout>[number], framed: boolean) {
  Object.assign(f.el.style, { left: `${box.x}px`, top: `${box.y}px`, width: `${box.w}px`, height: `${box.h}px` });
  Object.assign(f.body.style, { left: `${dx}px`, top: `${dy}px` });
  if (framed) missionState.placed.clusters.set(JSON.stringify([f.c.entry]), box);
  if (f.c.phase !== "up") {
    for (const el of f.el.querySelectorAll(".lit")) el.classList.remove("lit");
    return;
  }
  const offset = <R extends G.Rect>(r: R) => ({ ...r, x: r.x + box.x + dx, y: r.y + box.y + dy });
  for (const [id, r] of f.state.placed.cards) {
    const key = f.key(id);
    targets.set(key, { frame: f, id });
    missionState.cards.set(key, f.state.cards.get(id)!);
    missionState.placed.cards.set(key, offset(r));
  }
  for (const [id, r] of f.state.placed.clusters) {
    missionState.clusters.set(f.key(id), f.state.clusters.get(id)!);
    missionState.placed.clusters.set(f.key(id), offset(r));
  }
}

function draw() {
  if (view === "recorder") {
    const faults = recorderHosts().filter((x) => x.up).flatMap((x) => x.within(() => (hostCan("ledger") ? [] : [t("mission.noLedgerFault", { host: hostName() })])));
    fault.hidden = !faults.length;
    fault.textContent = faults.join(" · ");
    return recorder.draw();
  }
  step("crew.draw", drawCrew);
}

function drawCrew() {
  const connections = orderedConnections();
  const multi = connections.length > 1;
  const framed = multi || connections[0]?.phase !== "up";
  for (const [entry, f] of frames) {
    if (connections.includes(f.c)) continue;
    f.state.paused = true;
    f.el.remove();
    f.panel.remove();
    frames.delete(entry);
  }
  for (const c of connections) if (!frames.has(c.entry)) frames.set(c.entry, createFrame(c));
  const ordered = connections.map(c => frames.get(c.entry)!);
  const old = missionState.placed.cards.get(missionState.lit ?? "");
  const order = connections.map(c => c.entry).join(",");
  let changed = order !== crewOrder;
  crewOrder = order;
  missionState.numbered = [];
  const faults: string[] = [];
  const now = Date.now();
  const zoom = appZoom();
  const chrome = framed ? 2 * G.HOST_PAD : 0;
  const canvasWidth = canvas.clientWidth;
  const width = Math.max(320, Math.floor(canvasWidth / zoom) - 2 * chrome);
  for (const f of ordered) {
    const { state, c } = f;
    const up = c.phase === "up";
    f.route = routeOf(c.entry)!;
    withinHost(f.route, () => {
      const sig = `${width} ${boardSignature(now, multi, c, f.route.generation)}`;
      if (sig !== state.drawnSig || f.projects !== S.projects || f.themes !== S.themes) {
        changed = true;
        f.projects = S.projects;
        f.themes = S.themes;
        f.wants = f.renderer.prepare(width);
        f.room = -1;
        state.drawnSig = sig;
        drawHostHead(f);
        f.el.classList.toggle("framed", framed);
        f.el.classList.toggle("offline", !up);
        f.body.inert = !up;
        f.head.hidden = !framed;
      }
      if (!up) return;
      missionState.numbered.push(...state.numbered.map(f.key));
      if (!hostCan("ledger")) faults.push(t("mission.noLedgerFault", { host: hostName() }));
    });
  }
  if (changed) {
    // The selected Host's panel and the fault line take height from the canvas.
    const lit: [number, string] | null = missionState.lit ? JSON.parse(missionState.lit) : null;
    const withCards = ordered.filter(f => f.c.phase === "up" && f.state.m.sess.size);
    const panel = withCards.find(f => lit && f.c.entry === lit[0] && f.state.m.sess.has(lit[1])) ?? withCards[0] ?? frames.values().next().value;
    for (const f of ordered) {
      f.panel.hidden = f !== panel;
      f.panel.classList.toggle("folded", !f.state.panelOpen);
    }
    fault.hidden = !faults.length;
    fault.textContent = faults.join(" · ");
  }
  const canvasHeight = canvas.clientHeight;
  const height = Math.floor(canvasHeight / zoom);
  const size = `${canvasWidth} ${canvasHeight} ${zoom}`;
  if (!changed && size === crewSize) return drawPanel();
  crewSize = size;
  targets.clear();
  missionState.cards.clear();
  missionState.clusters.clear();
  missionState.placed.cards.clear();
  missionState.placed.clusters.clear();
  const rooms = G.shareHeight(ordered.map((f) => f.wants), height - (framed ? 2 * G.HOST_PAD + ordered.length * (G.HOST_HEAD + G.HOST_PAD) + (ordered.length - 1) * G.HOST_GAP : 0));
  ordered.forEach((f, i) => {
    if (f.room === rooms[i]) return;
    f.room = rooms[i];
    withinHost(f.route, () => f.renderer.place(f.room));
  });
  const layout = G.hostFrameLayout(ordered.map((f) => f.state.placed), framed);
  const last = layout[layout.length - 1]?.box;
  missionState.placed.w = last ? last.x + last.w + (framed ? G.HOST_PAD : 0) : 0;
  missionState.placed.h = last ? last.y + last.h + (framed ? G.HOST_PAD : 0) : 0;
  ordered.forEach((f, i) => placeFrame(f, layout[i], framed));
  if (!missionState.cards.has(missionState.lit ?? "")) {
    missionState.lit = G.navNearest(missionState.placed.cards, old ? { x: old.x + old.w / 2, y: old.y + old.h / 2 } : { x: 0, y: 0 });
  }
  if (missionState.lit) light(missionState.lit, false, false);
  else drawPanel();
  if (!root.hidden) applyView();
}

function selected() { return targets.get(missionState.lit ?? ""); }
function drawPanel() {
  if (view === "recorder") return;
  const target = selected();
  for (const f of frames.values()) {
    f.state.lit = target?.frame === f ? target.id : null;
    f.panel.hidden = f !== (target?.frame ?? frames.values().next().value);
    f.state.paused = f.panel.hidden || missionState.paused || !liveRoute(f.route);
    if (!f.panel.hidden) withinHost(f.route, f.detail.drawPanel);
  }
}
async function read() {
  if (view === "recorder") return;
  const f = selected()?.frame;
  if (f && liveRoute(f.route)) await withinHost(f.route, f.detail.read);
}
function togglePanel() {
  const f = selected()?.frame ?? frames.values().next().value;
  if (f) withinHost(f.route, f.detail.togglePanel);
}
function openCard(key: string, max: boolean) {
  const target = targets.get(key);
  if (!target) return;
  const { frame, id } = target;
  if (!liveRoute(frame.route) || !withinHost(frame.route, () => sessions.has(id))) return;
  frame.c.folded = false;
  focusConnection(frame.c, false);
  closeMission(id, max);
}

/** A waiting card out of view: a tick with its name at the edge of the view, toward it. Two at one place stand side by side. */
function drawTicks() {
  const vw = canvas.clientWidth;
  const vh = canvas.clientHeight;
  const [w, h] = [180 * appZoom(), 28 * appZoom()];
  const pad = 8 * appZoom();
  const edges: Edge[] = [];
  for (const [id, el] of missionState.cards) {
    if (!el.classList.contains("waiting")) continue;
    const r = missionState.placed.cards.get(id) ?? missionState.placed.clusters.get(id);
    if (!r) continue;
    // The ticks stand inside the edge, left of the zoom bar.
    const at = G.edgeTick(missionState.view, r, vw, vh, w, h);
    if (at) {
      at.x = Math.max(pad, Math.min(at.x, vw - w - 170 * appZoom()));
      at.y = Math.max(pad, Math.min(at.y, vh - h - pad));
      for (const e of edges) if (e.at && Math.abs(e.at.y - at.y) < h && Math.abs(e.at.x - at.x) < w) at.x = e.at.x + w + pad > vw - w ? pad : e.at.x + w + pad;
    }
    const s = targets.get(id)?.frame.state.m.sess.get(targets.get(id)!.id);
    const name = s ? cardName(s) : "";
    edges.push({ id, at, name, title: t("mission.waits", { name }) });
  }
  drawEdges(edges);
}

// ---- The view ----

const { applyView, fit, openView, zoomBy, light, nextWaitingCard, go, openMenu } = createNavigation(missionState, { canvas, world, zoomLevel, zoomBar, find, root }, {
  appZoom, zoomBtn, drawTicks, drawPanel, read, open: openCard,
});

/** The card text, marks and tree order. The Host's Ledger generation covers its tasks and hand-offs. */
function boardSignature(now: number, multi: boolean, c: Connection, generation: number): string {
  const secs = treeSections(multi).map((sec) => [sec.fleet, sec.fleet && faceSig(`fleet:${sec.fleet}`)[1], sec.projects.map((p) => p.name)]);
  const cards = [...sessions.values()].map(s => {
    const at = s.state === "done" ? sinceAt(s) : undefined;
    const failure = failed(s);
    const message = s.state === "waiting" || failure ? reported(s)?.msg?.trim() : null;
    const face = s.coordinator || s.skipper ? [faceSig(s.coordinator ? null : s.skipper!), !!s.watch && !s.watch.failure, watcherFailed(s)] : null;
    return [
      s.id, s.started_at, s.cwd, s.coordinator, s.skipper, s.retiring, cardName(s), agentKind(s), s.theme,
      search.value && agentName(s), s.role === "shell" && (s.foreground_program ?? ""), s.state, s.unread,
      s.agent_exit, s.exit_code, s.waiting_cause, failure, statusNote(s), childrenNote(s), message,
      sinceText(s, now), at !== undefined && clockTime(at), face,
    ];
  });
  return JSON.stringify([cards, hostCan("ledger") ? ledgerGeneration : null, secs, S.groups.map(g => sessionsOf(g.layout)),
    skiffAgentSession()?.id, S.skiffAgent?.skippers_order, search.value, language(), hostName(), titleOfHost(c), multi, c.phase, generation, missionState.numbered.length]);
}

/** The board's size changed: the window, the panel's fold, the zoom. The picture follows in the same frame. */
new ResizeObserver(() => {
  if (!root.hidden && !missionState.paused && view === "crew") draw();
}).observe(canvas);

function tick() {
  if (missionState.paused) return;
  // A pan draws its own frames. The model and layout rebuild only when an input, the size or the time text changed.
  if (!missionState.pan?.moved) draw();
  void read();
}

// ---- The pointer: pan and click ----

attachPointer(missionState, canvas, root, { light, go, applyView, zoomBy });

// ---- The keys ----

export function missionOpen(): boolean {
  return !root.hidden;
}

export const { missionKey, pickSkipper, toggleSearch } = createKeyboard(missionState, { root, find, search }, {
  missionOpen, light, go, fit, zoomBy, draw, nextWaitingCard, togglePanel, openMenu,
  toggleView, recorder: (cmd) => view === "recorder" && recorder.run(cmd),
});

const topbar = () => document.getElementById("topbar");

/**
 * What the motion code (missionMotion.ts) drives. The board owns what shows;
 * the motion owns when and how it comes and goes.
 */
export const board = {
  root,
  /** To the lit session, or with the Recorder the lit row's pane. */
  go(max = false) {
    if (view === "recorder") recorder.run(max ? "go-max" : "go");
    else go(max);
  },
  /** Builds the board lit on `focus` and reads its screen once. Shows nothing. */
  async prepare(focus: string | null) {
    missionState.paused = false;

    search.title = t("mission.searchTip", { key: keyLabel("palette") });
    const route = pageRoute();
    missionState.lit = focus && route ? keyOf(route.entry, focus) : null;
    // The Recorder draws once the root shows: it measures its width.
    recorderFocus = focus;
    if (view === "recorder") return;
    // Measure at the opening size while the panes still show during the screen read.
    root.classList.add("measuring");
    try { draw(); } finally { root.classList.remove("measuring"); }
    if (frames.size === 1) await read();
  },
  /** Shows the prepared board and starts the screen and state updates. */
  start() {
    missionState.paused = false;
    // Focus mode and maximize leave the top bar inert. The board shows it, and its search is in it.
    topbar()?.toggleAttribute("inert", false);
    if (view === "recorder") {
      recorder.show(recorderFocus);
      draw();
    }
    else {
      draw();
      openView();
    }
    if (view === "crew") light(missionState.lit, false);
    window.clearInterval(missionState.timer);
    missionState.timer = window.setInterval(tick, TICK);
  },
  /** No draw or read from here on: the board is about to go. */
  stop() {
    missionState.paused = true;
    for (const f of frames.values()) f.state.paused = true;
    window.clearInterval(missionState.timer);
  },
  /** Empty and hidden. */
  clear() {
    window.clearInterval(missionState.timer);
    topbar()?.toggleAttribute("inert", document.body.classList.contains("focus-mode"));
    root.hidden = true;
    recorder.hide();
    recorder.reset();
    missionState.pan = null;
    canvas.classList.remove("panning");
    for (const f of frames.values()) {
      f.state.paused = true;
      f.el.remove();
      f.panel.remove();
    }
    frames.clear();
    targets.clear();
    missionState.cards.clear();
    missionState.clusters.clear();
    clearEdges();
  },
};
