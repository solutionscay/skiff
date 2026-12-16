import { liveTrees } from "../app/attention";
import { hostFields, pageRoute, routeOf, withinHost, type HostRoute } from "../platform/invoke";
/**
 * The Skippers view: the side panel's second view, beside the tree. Each Host has its own
 * list: the Skiff agent (Admiral) first, then each fleet Skipper and project
 * Skipper in tree order. A row is the Skipper's avatar, its project or fleet,
 * the time of its last output, and the latest line of its work. A click or
 * Enter opens its pane. The rows are session rows, so the list keys work as
 * in the tree.
 *
 * Line 1 is the face, the model's icon in its own color, the name and the
 * fleet tag. Line 2 is one state word, then the work. The most urgent state
 * wins (`wordOf`). The number shows only while Ctrl+Shift is held. The time
 * of the last output is in the tooltip.
 *
 * Pinned Skippers (skipperPins.ts) are in one section above the Hosts. A pinned
 * Skipper moves there from its Host's list. The section mixes Hosts, so each of
 * its rows names its own Host in `data-host-entry`.
 */
import { agentName, scopeName } from "./model";
import { awayFace, faceSig, skipperFace } from "./skipperFace";
import { isPinned, pinKey, pins, togglePin, type Pin } from "./skipperPins";
import { keepPressedClick } from "./pressClick";
import { restoreFocus } from "./sidebarFocus";
import { setChildren } from "./sessionRows";
import { BELL, FAILED, FLAG, workingIcon } from "../appearance/stateIcon";
import { icon } from "../ui/icons";
import { agentIcon, launchIcon } from "../appearance/agentIcon";
import { ledgerWaiting, ledgerWorkTitle } from "./ledger";
import { reported } from "./programStatus";
import { isMac } from "../app/keys";
import { rowMenu, skiffAgentMenu } from "./menus";
import { revealSession } from "./view";
import { clearSelection, keepRow } from "./selection";
import { findRow, listItems } from "../app/keyboard";
import { connectEndpoint, connection, focusConnection, orderedConnections, retry, type Connection } from "../app/connections";
import { hostPrefix, knownHosts } from "../app/hosts";
import { hostIcon } from "../app/hostsPanel";
import { ctxMenu } from "../ui/contextMenu";
import type { MenuEntry } from "../ui/menu";
import { showError } from "../ui/alerts";
import { mainName, openSkiffAgent, projectWatch, SKIFF_AGENT_KEY, skiffAgentChoice, skiffAgentFolder, skiffAgentName, skiffWatch, startFleetSkipper, startProjectSkipper, startSkiffAgent, watcherFailed, type WatchState } from "../app/skiffAgent";
import { dragPin, dragSkipper } from "./skipperDrag";
import { skipperEntries, type Entry } from "./skipperOrder";
import { accent } from "../app/stateQueries";
import { DEFAULT_ACCENT, S } from "../app/state";
import { $, h } from "../ui/dom";
import { tally } from "../diagnostics/stalls";
import { render } from "../app/renderRequest";
import { t, tn } from "../i18n";
import { compactWhen } from "../i18n/time";

type SidebarView = "tree" | "skippers";

const VIEW_KEY = "skiff.sidebar.view";

function loadView(): SidebarView {
  try {
    return localStorage.getItem(VIEW_KEY) === "skippers" ? "skippers" : "tree";
  } catch {
    return "tree";
  }
}

let view: SidebarView = loadView();

/** True while the side panel shows the Skippers list. */
export const skippersOn = () => view === "skippers";

/** Shows the tree or the Skippers list. The choice lasts across restarts. */
export function setSidebarView(v: SidebarView) {
  if (v === view) return;
  view = v;
  try {
    localStorage.setItem(VIEW_KEY, v);
  } catch {
    /* the choice lasts for this run */
  }
  render("sidebar-view");
}

/** The Skippers that wait on the person: the count on the toggle. */
const waitingSkippers = () => liveTrees(() => skipperEntries(true).filter(e => e.s?.state === "waiting").length).reduce((sum,n) => sum + n, 0);

/** The ledger owner of a Skipper: "grand" for the Skiff agent, else its project or fleet scope. */
const ownerOf = (e: Entry) => (e.kind === "admiral" ? "grand" : e.scope);

/**
 * The latest line of a Skipper's work: its newest open ledger work, else the
 * message its program reported for the last turn, else the terminal title,
 * else the agent's name. The Skiff agent's work is the ledger's "grand" rows.
 */
function latestLine(e: Entry): string {
  const s = e.s;
  if (!s) {
    const a = skiffAgentChoice();
    return a ? t("sidebar.agentStart", { agent: a.id }) : t("sidebar.noAgentOn");
  }
  const owner = ownerOf(e);
  const work = owner ? ledgerWorkTitle(owner) : null;
  const msg = reported(s)?.msg?.trim();
  const title = s.title?.replace(/^[^\p{L}\p{N}]+/u, "").trim();
  return work || msg || title || agentName(s);
}

const CLOCK = '<circle cx="12" cy="12" r="10"></circle><path d="M12 7v5l3 2"></path>';
const SHELL = '<path d="M4 17l6-5-6-5"></path><path d="M12 19h8"></path>';

/** The bound Host, as a pin names it. */
const boundHost = () => pageRoute()?.endpoint ?? null;

/** The bound Host's rows: its Skippers that are not pinned. */
const hostRows = (all = skipperEntries(true)) => all.filter((e) => !isPinned({ host: boundHost(), scope: e.scope }));

/** The pins with a number key, in order. Admiral has none. */
const numberedPins = () => pins().filter((p) => p.scope !== null).slice(0, 9);

/** The Host rows with a number key. They count on from the pins. */
const numberedRows = (rows: Entry[]) => rows.filter((e) => e.kind !== "admiral").slice(0, 9 - numberedPins().length);

type Word = { key: string; text: string; mark: () => HTMLElement | null };

const mark = (paths: string) => () => icon(paths) as unknown as HTMLElement;

/**
 * The row's one state word. The most urgent wins: Needs you, Watcher failed,
 * Working, Waiting on N, Done, Idle, Agent exited. Waiting on N: the watcher
 * runs, the Skipper is idle, and N of its ledger tasks are sent or pending.
 */
function wordOf(e: Entry, watch: { state: WatchState } | null): Word {
  const s = e.s;
  if (!s) return { key: "off", text: t("skippers.wordOff"), mark: () => null };
  if (s.state === "waiting") return { key: "needs", text: t("skippers.wordNeeds"), mark: mark(BELL) };
  if (watcherFailed(s)) return { key: "watch-failed", text: t("skippers.wordWatchFailed"), mark: mark(FAILED) };
  if (s.state === "working") return { key: "working", text: t("skippers.wordWorking"), mark: workingIcon };
  const exited = s.state === "done" || s.agent_exit != null;
  const owner = ownerOf(e);
  const waits = owner ? ledgerWaiting(owner) : 0;
  if (!exited && watch?.state === "runs" && waits > 0) return { key: "waiting-on", text: tn("skippers.wordWaitingOn", waits), mark: mark(CLOCK) };
  if (s.unread) return { key: "done", text: t("skippers.wordDone"), mark: mark(FLAG) };
  if (!exited) return { key: "idle", text: t("skippers.wordIdle"), mark: () => null };
  return { key: "exited", text: t("skippers.wordExited"), mark: mark(SHELL) };
}

/** The list's state word for a coordinator: "grand" for the Skiff agent, else its scope. `null`: no Skipper runs. */
export function skipperStateWord(owner: string): { key: string; text: string } | null {
  const e = skipperEntries(true).find((x) => ownerOf(x) === owner);
  if (!e?.s) return null;
  const w = wordOf(e, watchOf(e));
  return { key: w.key, text: w.text };
}

/** The time today, else the day: "Oct 29". */
const when = (ms: number) => (ms ? compactWhen(ms) : "");

/** The watcher, as the tree's Skipper rows read it. */
function watchOf(e: Entry): { state: WatchState; text: string } | null {
  if (!e.s) return null;
  return e.kind === "admiral" ? skiffWatch(e.s) : projectWatch(e.s);
}

/** What a row shows, so an unchanged row is kept and its loops keep their phase. */
function rowSig(e: Entry, watch: { state: WatchState; text: string } | null, num: number): string {
  const s = e.s;
  return JSON.stringify([
    e.kind, e.name, s?.id ?? null, s?.state ?? null, s?.unread ?? false, s?.exit_code ?? null, s?.agent_exit ?? null,
    latestLine(e), wordOf(e, watch).text, when(s?.last_output_at ?? 0), watch, s ? S.selection.includes(s.id) : false,
    faceSig(e.kind === "admiral" ? null : e.scope), num,
  ]);
}

/** Opens a Skipper's pane, as a click on its row does. */
function openEntry(e: Entry) {
  const s = e.s;
  clearSelection();
  if (e.kind === "admiral") {
    if (s && !skiffAgentFolder()) return revealSession(s.id);
    if (!s) keepRow(SKIFF_AGENT_KEY);
    return openSkiffAgent();
  }
  revealSession(s!.id);
  requestAnimationFrame(() => keepRow(s!.id));
}

/** Ctrl+Shift+1..9 in the Skippers list: the Skipper with that number. */
export function pickSkipperRow(n: number) {
  const pinned = numberedPins();
  if (n <= pinned.length) {
    const pin = pinned[n - 1];
    openPin(pin);
    const id = pinnedRows().find((p) => pinKey(p.pin) === pinKey(pin))?.e.s?.id;
    return lightRow(id ?? pinKey(pin));
  }
  const e = numberedRows(hostRows())[n - 1 - pinned.length];
  if (!e) return;
  openEntry(e);
  lightRow(e.s!.id);
}

/** Lights a Skipper's row after a key opened it. A key can pick a row below the fold; a click cannot. */
function lightRow(key: string) {
  requestAnimationFrame(() => {
    keepRow(key);
    findRow(listItems(), key)?.scrollIntoView({ block: "nearest" });
  });
}

/** `num`: the row's number key, 0 for none. `p`: the row is in the Pinned section. */
function skipperRow(e: Entry, watch: { state: WatchState; text: string } | null, num: number, p?: PinnedRow): HTMLElement {
  const s = e.s;
  const off = !!p && p.c?.phase !== "up";
  const color = e.project ? accent(e.project) : DEFAULT_ACCENT;
  const row = h("button", "session-row sk-row" + (s && !off ? ` st-${s.state}` : "") + (off ? " offline" : "") + (s && S.selection.includes(s.id) ? " selected" : ""));
  row.type = "button";
  row.style.setProperty("--pc", color);
  if (s) row.dataset.session = s.id;
  else row.dataset.key = p ? pinKey(p.pin) : SKIFF_AGENT_KEY;
  if (p) row.dataset.pin = pinKey(p.pin);
  if (p?.route) row.dataset.hostEntry = String(p.route.entry);
  const name = h("span", "sk-name", e.kind === "fleet" ? scopeName(e.scope!) : e.name);
  const top = h("span", "sk-top");
  // The number key shows only while Ctrl+Shift is held (body.mods-held).
  if (num) top.appendChild(h("span", "sk-num", String(num)));
  // The model beside the face, as the tree shows it: the running agent, or the one a start runs. Its own color.
  // A pinned Skipper with no session has no model to show.
  if (s) top.append(agentIcon(s));
  else if (!p) top.append(launchIcon(skiffAgentChoice()));
  top.append(name);
  if (e.kind === "fleet") top.appendChild(h("span", "sk-tag", "fleet"));
  const hostName = p && knownHosts().length ? hostPrefix(p.pin.host) : "";
  if (hostName) {
    const on = h("span", "sk-host");
    on.append(hostIcon(p!.pin.host !== null), h("span", "sk-host-name", hostName));
    top.appendChild(on);
  }
  const word = p ? pinWord(p, watch) : wordOf(e, watch);
  const latest = p && !s ? "" : latestLine(e);
  const state = h("span", `sk-state w-${word.key}`);
  const m = word.mark();
  if (m) state.appendChild(m);
  state.appendChild(document.createTextNode(word.text));
  const line = h("span", "sk-line");
  line.append(state, h("span", "title", latest));
  const text = h("span", "sk-text");
  text.append(top, line);
  const face = p && !p.route ? awayFace(p.pin.host, e.scope, 40) : skipperFace(e.scope, 40);
  face.classList.add("sk-face");
  row.append(face, text);
  if (e.scope && !p) row.dataset.scope = e.scope;
  const who = e.kind === "admiral" ? t("skippers.admiral", { name: e.name }) : t(e.kind === "fleet" ? "skipper.avatarFleet" : "skipper.avatarProject", { scope: scopeName(e.scope!), skipper: "Skipper" });
  const what = hostName ? t("skippers.onHost", { what: who, host: hostName }) : who;
  const vars = { what, line: latest, state: word.text, watch: watch?.text ?? "" };
  row.setAttribute("aria-label", !latest ? t("skippers.rowLabelShort", vars) : watch?.text ? t("skippers.rowLabelWatch", vars) : t("skippers.rowLabel", vars));
  const last = when(s?.last_output_at ?? 0);
  const tip = [last ? t("skippers.lastOutput", { time: last }) : "", watch?.text ?? ""].filter(Boolean).join("\n");
  if (tip) row.title = tip;
  row.addEventListener("mousedown", (ev) => {
    // A press on a pin of another Host can become a drag, which stays on this Host:
    // the keys stay where they are, and the click switches.
    if (ev.button === 0 && p?.route && p.route.entry !== pageRoute()?.entry) ev.preventDefault();
    else if (ev.button === 0) row.focus();
    if (p) dragPin(ev, row, pinKey(p.pin), name.textContent ?? "");
    else if (e.scope) dragSkipper(ev, row, e.scope, name.textContent ?? "");
  });
  row.addEventListener("click", () => (p ? openPin(p.pin) : openEntry(e)));
  row.addEventListener("contextmenu", (ev) => {
    ev.preventDefault();
    // The press made the row's Host the bound one, so its name is this pin's Host.
    const pin = pinEntry(p?.pin ?? { host: boundHost(), scope: e.scope });
    if (s) rowMenu(s, ev.clientX, ev.clientY, [pin]);
    else if (p && (off || p.pin.scope !== null)) ctxMenu.open(ev.clientX, ev.clientY, name.textContent ?? "", [pin]);
    else skiffAgentMenu(null, ev.clientX, ev.clientY, [pin]);
  });
  return row;
}

/** Pin or Unpin. Only the menus of the Skippers list have it. */
const pinEntry = (pin: Pin): MenuEntry => ({ icon: "view-pin", label: t(isPinned(pin) ? "skippers.unpin" : "skippers.pin"), run: () => togglePin(pin) });

/**
 * A row of the Pinned section. `c`: its Host's connection, absent while the
 * Host is disconnected. `route`: set once that Host answered in this run, so
 * its sessions and projects are known. `e.s` is null with no session.
 */
interface PinnedRow {
  pin: Pin;
  c?: Connection;
  route?: HostRoute;
  e: Entry;
}

/** The entry of a pin with no session: its name comes from the pin. `seen`: its Host is bound. */
function emptyEntry({ scope }: Pin, seen: boolean): Entry {
  if (scope === null) return { kind: "admiral", s: null, name: seen ? skiffAgentName() : mainName(null), scope, project: null };
  if (scope.startsWith("fleet:")) return { kind: "fleet", s: null, name: scope.slice(6), scope, project: null };
  return { kind: "project", s: null, name: scope, scope, project: (seen && S.projects.find((p) => p.name === scope)) || null };
}

function pinnedRows(): PinnedRow[] {
  const entries = new Map<number, Entry[]>();
  return pins().map((pin) => {
    const c = orderedConnections().find((x) => x.endpoint === pin.host);
    const route = c && routeOf(c.entry);
    if (!route?.host) return { pin, c, e: emptyEntry(pin, false) };
    return withinHost(route, () => {
      let all = entries.get(route.entry);
      if (!all) entries.set(route.entry, (all = skipperEntries(true)));
      return { pin, c, route, e: all.find((e) => e.scope === pin.scope) ?? emptyEntry(pin, true) };
    });
  });
}

/** A pinned row's state word: its Host's link first, then the Skipper's own state. */
function pinWord(p: PinnedRow, watch: { state: WatchState } | null): Word {
  if (p.c?.phase === "up") return wordOf(p.e, watch);
  return { key: "off", text: t(p.c?.phase === "connecting" && !p.route ? "skippers.wordConnecting" : "skippers.wordOffline"), mark: () => null };
}

/**
 * Opens a pinned Skipper: its Host becomes the focused one, and its pane
 * shows. One with no session starts. With its link down, the Host shows with
 * no start. A Host that has not answered yet is connected, or tried again.
 */
function openPin(pin: Pin) {
  const p = pinnedRows().find((x) => pinKey(x.pin) === pinKey(pin));
  if (!p) return;
  if (!p.c) return void connectEndpoint(pin.host).catch(showError);
  if (!p.route) return retry(p.c);
  focusConnection(p.c, false);
  const up = p.c.phase === "up";
  if (up && p.e.s) return openEntry(p.e);
  clearSelection();
  if (p.e.s) {
    const id = p.e.s.id;
    revealSession(id);
    requestAnimationFrame(() => keepRow(id));
    return;
  }
  keepRow(pinKey(pin));
  if (!up) return;
  if (p.e.kind === "admiral") startSkiffAgent();
  else if (p.e.kind === "fleet") void startFleetSkipper(p.e.name);
  else startProjectSkipper(p.e.name);
}

let pinBox: { el: HTMLElement; list: HTMLElement } | null = null;
let pinKept = new Map<string, [sig: string, row: HTMLElement]>();

function pinSection() {
  if (pinBox) return pinBox;
  const el = h("section", "sk-pinned");
  el.setAttribute("aria-label", t("skippers.pinned"));
  const list = h("div", "sk-pinned-rows");
  // As in a Host's tree: the Host of the row you right-click or move the keys into becomes
  // the focused one. A left press waits for its click (openPin), because it can be a drag.
  for (const event of ["pointerdown", "focusin", "contextmenu"]) {
    list.addEventListener(event, (ev) => {
      if (event === "pointerdown" && (ev as PointerEvent).button === 0) return;
      const row = (ev.target as Element).closest<HTMLElement>("[data-host-entry]");
      const c = row && connection(Number(row.dataset.hostEntry));
      if (c) focusConnection(c, false);
    }, true);
  }
  keepPressedClick(list);
  el.append(h("div", "sk-pinned-head", t("skippers.pinned")), list);
  return (pinBox = { el, list });
}

/** The Pinned section above the Hosts, or null with no pin. Unchanged rows stay. */
export function renderPinned(): HTMLElement | null {
  const rows = pinnedRows();
  if (!rows.length) return null;
  const { el, list } = pinSection();
  const active = document.activeElement as HTMLElement | null;
  const key = active && list.contains(active) ? active.dataset.session ?? active.dataset.key : undefined;
  const nums = numberedPins().map(pinKey);
  const next = new Map<string, [string, HTMLElement]>();
  for (const p of rows) {
    const id = pinKey(p.pin);
    const num = nums.indexOf(id) + 1;
    const build = (): [string, HTMLElement] => {
      const watch = p.route && p.c?.phase === "up" ? watchOf(p.e) : null;
      const sig = JSON.stringify([rowSig(p.e, watch, num), p.route?.entry ?? null, p.c?.phase ?? null, knownHosts().length ? hostPrefix(p.pin.host) : null]);
      const old = pinKept.get(id);
      return old && old[0] === sig ? old : [sig, (tally("sidebar.row"), skipperRow(p.e, watch, num, p))];
    };
    next.set(id, p.route ? withinHost(p.route, build) : build());
  }
  pinKept = next;
  const drawn = [...next.values()].map(([, row]) => row);
  if (list.children.length !== drawn.length || drawn.some((row, i) => list.children[i] !== row)) {
    setChildren(list, drawn);
    // Only the focused Host's row takes the keys back: focus on another one would switch Hosts.
    if (key && active?.dataset.hostEntry === String(pageRoute()?.entry)) restoreFocus(list, key, null, []);
  }
  return el;
}

/** Ctrl+Shift (⌘+Shift on macOS) held: the rows show their number keys. */
function syncMods(e: KeyboardEvent) {
  const held = (isMac ? e.metaKey : e.ctrlKey) && e.shiftKey;
  if (document.body.classList.contains("mods-held") !== held) document.body.classList.toggle("mods-held", held);
}
window.addEventListener("keydown", syncMods, true);
window.addEventListener("keyup", syncMods, true);
window.addEventListener("blur", () => document.body.classList.remove("mods-held"));

let kept = new Map<string, [sig: string, row: HTMLElement]>();

hostFields(() => ({ kept: new Map<string,[string,HTMLElement]>() }), () => ({ kept }),
  (f) => { ({ kept } = f); });

/** Draws the Skippers list into the side panel. Unchanged rows stay. */
export function renderSkippers(side: HTMLElement) {
  const next = new Map<string, [string, HTMLElement]>();
  const rows: HTMLElement[] = [];
  const all = skipperEntries(true);
  const shown = hostRows(all);
  const nums = numberedRows(shown);
  const first = numberedPins().length + 1;
  for (const e of shown) {
    const key = e.s?.id ?? SKIFF_AGENT_KEY;
    const watch = watchOf(e);
    const at = nums.indexOf(e);
    const num = at < 0 ? 0 : first + at;
    const sig = rowSig(e, watch, num);
    const old = kept.get(key);
    const row = old && old[0] === sig ? old[1] : (tally("sidebar.row"), skipperRow(e, watch, num));
    next.set(key, [sig, row]);
    rows.push(row);
  }
  kept = next;
  // With every Skipper pinned, the list is empty and says nothing.
  if (!all.length) rows.push(h("div", "note-row", t("skippers.none")));
  if (side.children.length === rows.length && rows.every((r, i) => side.children[i] === r)) return;
  side.replaceChildren(...rows);
}

/** The TREE | SKIPPERS toggle at the top of the side panel, with the count of Skippers that wait. */
export function renderViewToggle() {
  const bar = $<HTMLElement>("sidebar-view");
  if (!bar.childElementCount) {
    for (const [v, label] of [["tree", t("skippers.tabTree")], ["skippers", t("skippers.tabSkippers")]] as const) {
      const b = h("button", "sv-tab", label);
      b.type = "button";
      b.tabIndex = -1;
      b.dataset.view = v;
      b.addEventListener("click", () => setSidebarView(v));
      bar.appendChild(b);
    }
    bar.lastElementChild!.appendChild(h("span", "sv-count"));
  }
  for (const b of bar.querySelectorAll<HTMLElement>(".sv-tab")) {
    const on = b.dataset.view === view;
    b.classList.toggle("on", on);
    b.setAttribute("aria-pressed", String(on));
  }
  const n = waitingSkippers();
  const count = bar.querySelector<HTMLElement>(".sv-count")!;
  if (count.textContent !== (n ? String(n) : "")) count.textContent = n ? String(n) : "";
}
