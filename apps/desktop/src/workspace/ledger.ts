import { tabIcon } from "../ui/tabIcons";
import { accepts, pageRoute, type HostRoute } from "../platform/invoke";
import { ctxMenu } from "../ui/contextMenu";
import type { MenuEntry } from "../ui/menu";
import { animate } from "./ledgerMotion";
import { still } from "../ui/motion";
/**
 * The Ledger: Skipper's tasks, in a panel at the right of its pane. It shows
 * only while Skipper's pane is the one pane on screen, or the left pane of its
 * Skipper split (`skipperSplit.ts`). Focus mode keeps it; maximize hides it
 * with the other chrome.
 *
 * Three sections, each shown when it has work. Working: an agent is on the
 * work now (a sent task whose pane works or ended its turn), in send order.
 * Open: the work is not closed and no agent is on it: the rows that need the
 * person first, then done tasks, then the rest. A row that needs the person
 * turns amber. Finished: the work Skipper closed on the person's word, newest
 * first, the last 100. A plan is a head row with its tasks always open under
 * it, and it counts as one item. Rows slide to their new place and fade in or
 * out; a close slides the work down into Finished.
 *
 * Ctrl+Shift+Right from Skipper's pane gives the keys to the panel, and opens
 * a folded one. Ctrl+Shift+Up/Down, or the plain arrows, step the lit row.
 * Enter does the row's click. Ctrl+Shift+Left or Esc gives the keys back to
 * Skipper's pane. The lit row stays across redraws.
 *
 * A click on a row does the main action for its state: open the pane or the
 * result. A live pane opens in the Skipper split, so the Skipper view stays. Small icons at the right edge do the rest, only when they apply:
 * the pane or the result. The panel never writes a task: only Skipper changes rows.
 * A schedule has a menu and a page of its own (schedulePage.ts), and "+" in the head makes one. No task row has one. The rows come read-only from the selected Host
 * (`ledger@1`), again on each change to its ledger. A result shows in the
 * page's own viewer, read by the Host from its row: no path opens here.
 *
 * An open workspace (#154) filters the rows by their project: its projects'
 * work, and work with no project. A plan shows by its own project or a visible
 * task, with only visible tasks under it. All work, in the head, shows every row.
 * The filter is a view: no row changes.
 *
 * Project Skippers (#project-skippers): the panel also shows beside a
 * project Skipper's pane. It shows the scope of the Skipper beside it: all
 * projects for the Skiff agent, the fleet for a fleet Skipper, the project
 * for a project Skipper. A
 * hand-off nests under its plan with its Skipper's face in place of the
 * state's mark, and its tasks nest one more step. A project Skipper's own
 * rows show the project's letters.
 *
 * The person can fold the panel to a rail: a chevron, and the amber count of
 * the tasks that need them. The fold stays in localStorage on this machine.
 * A fold or an unfold slides the width; a saved fold at start does not.
 */
import { listen } from "@tauri-apps/api/event";
import { keyLabel } from "../app/keys";
import { render } from "../app/renderRequest";
import { panelsCovered } from "../terminal/terminalRuntime";
import { openSkiffAgent, projectSkipperOf, projectSkippers, skiffAgentSession } from "../app/skiffAgent";
import { accent, place } from "../app/stateQueries";
import { canSplitWith, showChild, splitChild } from "./skipperSplit";
import { S, sessions } from "../app/state";
import type { SessionInfo } from "../platform/types";
import { openLedgerResult, previewToken } from "../terminal/peek";
import { fitWithLayout } from "../terminal/terminal";
import { panes } from "../terminal/terminalState";
import type { Action } from "../app/keys";
import { h, setAttr, setHidden, setText } from "../ui/dom";
import { scopeFleet, scopeName } from "./model";
import { keepRow } from "./selection";
import { refocusTerminal, revealSession } from "./view";
import { ledgerAllWork, setLedgerAllWork, workspaceName, workspaceOpen } from "./profile";
import { language, t, tn } from "../i18n";
import { byUid, error, generation, ledgerRows, ledgerTitle, ledgerWorkTitle, loaded, loadLedger as loadRows, titleOf, type Entry } from "./ledgerStore";
import { loadSchedules, scheduleError, scheduleGeneration, schedules, targetScope, type Schedule } from "./scheduleStore";
import { actInPane, confirmDelete, scheduleActGeneration, scheduleActs, type ScheduleAct } from "./scheduleActions";
import { runRows, scheduleClock, scheduleRows, shownSchedules } from "./ledgerSchedules";
import { drawPage, fieldKey, focusName, forget, leavePage, NEW, pageGeneration, settled, unsaved } from "./schedulePage";
import { hostCan } from "../app/hostCaps";
import { faceMark, hasFace, markSlot, stateMark } from "./ledgerMarks";
import { faceSig } from "./skipperFace";
import { filter, ledgerCounts, taskTargets, type Target, ledgerNeeds, ledgerWaiting, NEED, needing, needWord, opens, LedgerInputs, projectionKey, sections, shownOwner, taskState, units, type Look, type State, type Unit } from "./ledgerModel";

export { ledgerCounts, ledgerNeeds, ledgerWaiting, ledgerRows, ledgerTitle, ledgerWorkTitle, needWord, taskState };

/** Reads the rows and the schedules again. */
export async function loadLedger() {
  await Promise.all([loadRows(), loadSchedules()]);
}

/** The tab on screen: the tasks, or the schedules. It lasts on this machine. */
type Tab = "tasks" | "schedules";
const TAB_KEY = "skiff.ledgerTab";
let tab: Tab = (() => {
  try {
    return localStorage.getItem(TAB_KEY) === "schedules" ? "schedules" : "tasks";
  } catch {
    return "tasks";
  }
})();
/** The schedule whose page shows in the Schedules tab, or NEW. Null: the list. */
let series: string | null = null;
/** Where the list stood when a page opened. */
let listTop = 0;

function setTab(next: Tab) {
  if (tab === next) return;
  tab = next;
  series = null;
  lit = litNext = null;
  try {
    localStorage.setItem(TAB_KEY, next);
  } catch {
    /* the tab lasts for this run */
  }
  render();
}

/** The Schedules tab shows: the Host offers schedules. */
const scheduleTab = () => tab === "schedules" && hostCan("schedules");

const listEl = () => document.querySelector<HTMLElement>("#ledger .lg-list");

/** Opens a schedule's page, a new one's, or the list. Back in the list, the keys are on the schedule that was open. */
function openSeries(uid: string | null) {
  const list = listEl();
  if (!series && list) listTop = list.scrollTop;
  lit = litNext = uid || !series ? null : `sc:${series}`;
  series = uid;
  render();
  requestAnimationFrame(() => {
    const list = listEl();
    if (list) list.scrollTop = uid ? 0 : listTop;
    if (uid === NEW) focusName();
    else if (keys) light();
  });
}

/**
 * Settings › Schedules opens a schedule's page, or with null a new one's. The
 * panel shows only beside a Skipper: the one on screen, else the Skipper that
 * gets the task, else Admiral or any other that runs. With none, Admiral starts.
 */
export function showSchedule(uid: string | null) {
  const s = schedules.find((x) => x.uid === uid);
  S.maximized = null;
  if (folded) toggleFold();
  setTab("schedules");
  if (!wanted()) {
    const scope = s && targetScope(s);
    const skipper = (scope && projectSkipperOf(scope)) || skiffAgentSession() || projectSkippers()[0];
    if (skipper) revealSession(skipper.id);
    else openSkiffAgent();
  }
  setKeys(true);
  openSeries(uid ?? NEW);
}

/** Run now waits for the saves of the page: a run takes what the person reads there. */
async function act(s: Schedule, a: ScheduleAct, on: HostRoute | null) {
  if (a === "run-now" && !(await settled(s, on))) return;
  await actInPane(s, a, on);
}

/** The schedule whose menu is open: its ⋯ stays on screen. */
let menuOf: string | null = null;
function markMenu(uid: string | null) {
  menuOf = uid;
  for (const b of document.querySelectorAll<HTMLElement>("#ledger .sc-more")) setAttr(b, "aria-expanded", String(b.dataset.uid === uid));
}

const sameHost = (on: HostRoute | null) => pageRoute()?.entry === on?.entry;

/** After a menu or a dialog: the keys go to the schedule's row, in a series to its lit run. */
function toSchedule(s: Schedule, on: HostRoute | null) {
  if (!sameHost(on) || !scheduleTab() || folded || !ledgerShown()) return refocusTerminal();
  if (!series) lit = `sc:${s.uid}`;
  setKeys(true);
  light();
}

/** A schedule's menu. `all`: with Run now and Pause; the ⋯ of a series leaves them to its buttons. */
function scheduleMenu(s: Schedule, on: HostRoute | null, x: number, y: number, all: boolean) {
  const { runNow, pause, remove } = scheduleActs(s, on);
  const pick = (run: () => void) => () => {
    markMenu(null);
    toSchedule(s, on);
    run();
  };
  const entries: MenuEntry[] = [
    ...(all ? [runNow, pause].map((a) => ({ label: a.label, disabled: a.off, run: pick(() => void act(s, a.act, on)) })) : []),
    ...(series === s.uid ? [] : [{ label: t("schedules.editDots"), run: pick(() => sameHost(on) && openSeries(s.uid)) }]),
    ...(all || series !== s.uid ? [{ sep: true as const }] : []),
    { label: remove.label, danger: true, disabled: remove.off, run: pick(() => void removeSchedule(s, on)) },
  ];
  // The menu gives the keys to the terminal as it closes: the row takes them after that.
  ctxMenu.open(x, y, s.name, entries, () => {
    markMenu(null);
    queueMicrotask(() => toSchedule(s, on));
  });
  if (ctxMenu.isOpen) markMenu(s.uid);
}

/** Asks, then deletes. The list shows after it, with the keys on the next schedule. */
async function removeSchedule(s: Schedule, on: HostRoute | null) {
  const ok = await confirmDelete(s);
  toSchedule(s, on);
  if (!ok) return;
  if (sameHost(on)) {
    const list = shownSchedules(filter());
    const i = list.findIndex((x) => x.uid === s.uid);
    const next = list[i + 1] ?? list[i - 1];
    litNext = next ? `sc:${next.uid}` : null;
  }
  if (!(await actInPane(s, "rm", on))) return;
  forget(s, on);
  if (series === s.uid) {
    series = null;
    render();
  }
}

/** The menu key: the lit schedule's menu, or the open one's. False in the Tasks tab. */
function menuKey(): boolean {
  if (!scheduleTab()) return false;
  const s = series ? schedules.find((x) => x.uid === series) : null;
  const el = s ? document.querySelector<HTMLElement>("#ledger .sp-bar .sc-more") : rowEls().find((x) => x.dataset.key === lit);
  if (!el) return true;
  const r = el.getBoundingClientRect();
  if (s) scheduleMenu(s, pageRoute(), r.left, r.bottom, true);
  else el.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: r.left + 24, clientY: r.bottom }));
  return true;
}
export type { Entry };

/** Reads the ledger now and on each change. main.ts calls it once. */
export function startLedger() {
  const panel = document.getElementById("ledger");
  panel?.addEventListener("keydown", rowKey);
  // A click into a page's field or picker brings the keys to the panel, as Ctrl+Shift+Right does.
  panel?.addEventListener("focusin", (e) => {
    if (!keys && (e.target as HTMLElement).closest(".sp")) setKeys(true);
  });
  void listen<HostRoute>("skiff:ledger-changed", ({ payload }) => { if (accepts(payload)) void loadLedger(); });
  void loadLedger();
  // The time to the next run moves with no change of the ledger. The same words draw nothing.
  setInterval(() => {
    if (!document.hidden && drawn && scheduleTab() && !panelsCovered()) renderLedger();
  }, 30_000);
}

/** The coordinator's session the panel sits beside. */
function owner(): SessionInfo | null {
  const o = shownOwner();
  return o === "grand" ? skiffAgentSession() : o ? projectSkipperOf(o) : null;
}

/** The panel shows while a Skipper's pane is the one pane on screen. A preview a row opened keeps it; any other preview hides it. */
function wanted(): boolean {
  const token = previewToken();
  return !!owner() && !(token && token !== ours);
}

/** The panel is on screen: focus mode keeps it, maximize hides it. The fold acts only then. */
export function ledgerShown(): boolean {
  return wanted() && !S.maximized;
}

const FOLD_KEY = "skiff.ledgerFolded";
let folded = (() => {
  try {
    return localStorage.getItem(FOLD_KEY) === "1";
  } catch {
    return false;
  }
})();

export const ledgerFolded = () => folded;

/** Folds the panel to its rail, or opens it. Nothing while the panel is not on screen. */
export function toggleLedger() {
  if (!ledgerShown()) return;
  toggleFold();
  // At once: the terminal beside the panel takes its new size in the same frame.
  fitWithLayout();
  render();
}

function toggleFold() {
  folded = !folded;
  try {
    localStorage.setItem(FOLD_KEY, folded ? "1" : "0");
  } catch {
    /* the fold lasts for this run */
  }
}

/** The next draw of the open panel flashes the first row that needs the person. */
let flashNext = false;

function flashNeed(panel: HTMLElement) {
  const r = panel.querySelector<HTMLElement>(".lg-list .lg-row.need");
  if (!r) return;
  r.scrollIntoView({ block: "nearest" });
  r.classList.remove("flash");
  void r.offsetWidth;
  r.classList.add("flash");
}

/** A task's live pane shows in the Skipper split, and the Skipper view stays. `split` false: leave for the pane. */
function openPane(s: SessionInfo, split = true) {
  if (split && canSplitWith(s.id)) showChild(s.id, true);
  else revealSession(s.id);
  requestAnimationFrame(() => keepRow(s.id));
}

/** The row icons, at the stroke weight of the tree icons. */
const ICON = {
  fold: '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M3.5 1.5 7 5 3.5 8.5"/></svg>',
  unfold: '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M6.5 1.5 3 5l3.5 3.5"/></svg>',
  pane: '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><rect x=".65" y="1.15" width="8.7" height="7.7"/><path d="M2.6 3.8 4.2 5 2.6 6.2M5.2 6.4h2"/></svg>',
  add: '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M5 1v8M1 5h8"/></svg>',
  result: '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M2 .65h4L8.35 3v6.35H2z"/><path d="M5.8.65V3.2h2.55"/></svg>',
};

/** What a row does: its click and the icons at its right edge. */
interface Acts {
  click: (() => void) | null;
  icons: [keyof typeof ICON, string, () => void][];
}

/** The preview a Ledger row opened. The panel stays beside it. */
let ours = 0;

const result = (r: Entry) =>
  r.result_exists
    ? () => {
        openLedgerResult(r.uid, titleOf(r), r.hostId);
        ours = previewToken();
      }
    : null;

/** A task's actions: its click and its icon, from `taskTargets()`, which the Recorder shares. */
function taskActs(l: Look, fin: boolean): Acts {
  const { click, icon } = taskTargets(l, fin);
  const run = (x: Target | null) => (!x ? null : "result" in x ? result(x.result) : "skipper" in x ? () => openPane(x.skipper, false) : () => openPane(x.pane));
  const icons: Acts["icons"] = icon ? [["result" in icon ? "result" : "pane", t("result" in icon ? "ledger.openResult" : "ledger.openPane"), run(icon)!]] : [];
  return { click: run(click), icons };
}

const keptRows = new Map<string, { sig: string; row: HTMLElement }>();
let rowContext = 0;

/** A row's state in words, for a screen reader: its mark and its color say it on screen. */
const stateWord = (st: State, fin: boolean): string =>
  fin ? t("ledger.finished") : needWord(st) ?? t(st === "sent" ? "skippers.wordWorking" : st === "done" ? "skippers.wordDone" : "recorder.pending");

/** One 28px line, with its actions. */
function line(r: Entry, st: State, label: string, a: Acts, o: { plan?: boolean; kid?: boolean; kid2?: boolean; fin?: boolean; count?: string; shown?: string }): HTMLElement {
  const sig = JSON.stringify([r, byUid.get(r.parent ?? "")?.kind, st, label, o, rowContext, !!a.click, a.icons.map(([name, tip]) => [name, tip])]);
  const kept = keptRows.get(r.uid);
  if (kept?.sig === sig) return kept.row;
  const need = !o.fin && !!NEED[st];
  const row = h("div", `lg-row s-${st}` + (need ? " need" : "") + (o.plan ? " plan" : "") + (o.plan || r.kind === "handoff" ? " head" : "") + (o.kid ? " kid" : "") + (o.kid2 ? " kid2" : "") + (o.fin ? " fin" : "") + (o.shown ? " shown" : "") + (a.click ? "" : " dead"));
  // The child pane on screen: the 2px bar in its project color, no tint.
  if (o.shown) row.style.setProperty("--pc", o.shown);
  row.dataset.key = r.uid;
  row.tabIndex = -1;
  // No tooltip: the title names the row for a screen reader.
  row.setAttribute("aria-label", `${titleOf(r)}, ${stateWord(st, !!o.fin)}`);
  const acts = h("span", "lg-acts");
  for (const [name, tip, run] of a.icons) {
    const b = h("button", "lg-ico");
    b.type = "button";
    b.innerHTML = ICON[name];
    b.title = tip;
    b.setAttribute("aria-label", tip);
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      run();
    });
    acts.append(b);
  }
  // Disk use removed the work folder: the row stays, and says so.
  const flushed = !need && !r.result_exists && !!r.flushed_at;
  row.append(mark(r, st, !!o.fin), h("span", "lg-title", titleOf(r)), h("span", o.plan ? "lg-n" : "lg-pane", flushed ? t("ledger.resultFlushed") : label));
  if (o.count) row.append(h("span", "lg-n", o.count));
  row.append(acts);
  if (a.click) row.addEventListener("click", a.click);
  keptRows.set(r.uid, { sig, row });
  return row;
}

/**
 * The state's mark, the face of the Skipper a hand-off went to, or the
 * project's letters in its color on a project Skipper's top-level row. A task
 * under a project's hand-off keeps its state's mark. A fleet Skipper's task
 * shows its project's letters, so the list says which repository it is in.
 */
function mark(r: Entry, st: State, fin: boolean): HTMLElement {
  if (r.kind === "handoff" && hasFace(r.project)) return faceMark(r.project);
  const ownFleet = scopeFleet(r.owner) !== null;
  const tagged = r.kind !== "handoff" && (ownFleet || (r.owner !== "grand" && byUid.get(r.parent ?? "")?.kind !== "handoff"));
  const p = tagged ? S.projects.find((x) => x.name === (ownFleet ? r.project : r.owner)) : null;
  if (!p) return stateMark(fin ? "closed" : NEED[st] ? "needs" : st === "sent" ? "working" : st === "done" ? "done" : "none");
  const tag = h("span", "lg-tag", p.short);
  tag.style.setProperty("--pc", accent(p));
  return markSlot(tag);
}

/** "done/all" of a hand-off's tasks. */
const progress = (kids: Look[]) => (kids.length ? `${kids.filter((k) => k.st === "done").length}/${kids.length}` : "");

/** The project color of the row whose pane shows in the Skipper split, else undefined. */
function shownBar(l: Look): string | undefined {
  if (!opens(l) || l.pane!.id !== splitChild()) return undefined;
  return accent(place(l.pane!)?.project);
}

/** A task, or a hand-off with its tasks one step under it. `depth`: 0 at the top, 1 under a plan. */
function taskRows(l: Look, depth: 0 | 1, fin: boolean): HTMLElement[] {
  const row = line(l.r, l.st, (!fin && needWord(l.st)) || l.where, taskActs(l, fin), { kid: depth === 1, fin, count: l.kids ? progress(l.kids) : undefined, shown: shownBar(l) });
  const kids = (l.kids ?? []).map((k) => line(k.r, k.st, (!fin && needWord(k.st)) || k.where, taskActs(k, fin), { kid: depth === 0, kid2: depth === 1, fin, shown: shownBar(k) }));
  return [row, ...kids];
}

function unitRows(u: Unit, fin: boolean): HTMLElement[] {
  if (u.look) return taskRows(u.look, 0, fin);
  const kids = u.kids ?? [];
  // A plan row is a head for its tasks: its click opens plan.md.
  const res = result(u.r);
  const row = line(u.r, fin ? "done" : u.st, progress(kids), { click: res, icons: [] }, { plan: true, fin });
  return [row, ...kids.flatMap((k) => taskRows(k, 1, fin))];
}

/** The Skippers whose faces the two tabs show. Kept until the rows change. */
let faceScopes: { rows: number; schedules: number; list: Set<string | null> } | null = null;
function shownFaces(): Set<string | null> {
  if (faceScopes?.rows === generation && faceScopes.schedules === scheduleGeneration) return faceScopes.list;
  const list = new Set<string | null>();
  for (const r of ledgerRows()) if (r.kind === "handoff") list.add(r.project);
  for (const s of schedules) {
    const scope = targetScope(s);
    if (scope !== undefined) list.add(scope);
    for (const r of s.runs) for (const k of r.kids) if (k.kind === "handoff") list.add(k.project);
  }
  faceScopes = { rows: generation, schedules: scheduleGeneration, list };
  return list;
}

/** Presentation inputs also affect row marks and fallback actions. */
const presentation = new LedgerInputs();
function presentationKey(): number {
  presentation.add(language());
  presentation.add(S.projects.length);
  for (const p of S.projects) {
    presentation.add(p.name);
    presentation.add(p.short);
    presentation.add(accent(p));
  }
  presentation.add(skiffAgentSession()?.id);
  for (const s of projectSkippers()) {
    presentation.add(s.id);
    presentation.add(s.skipper);
  }
  for (const scope of shownFaces()) for (const v of faceSig(scope)) presentation.add(v);
  return presentation.finish();
}

const sectionRows = new Map<string, HTMLElement>();

/** The panel's list was on screen at the last render, so a change can move. */
let drawn = false;

/** A click does not take the keys: the terminal that has them keeps them. */
const keepKeys = (b: HTMLElement) => b.addEventListener("mousedown", (e) => e.preventDefault());

function foldButton(name: "fold" | "unfold"): HTMLButtonElement {
  const b = h("button", "lg-fold") as HTMLButtonElement;
  b.type = "button";
  b.innerHTML = ICON[name];
  keepKeys(b);
  b.addEventListener("click", toggleLedger);
  return b;
}

/** A tooltip with the fold key, which `[keys]` can change. */
function foldTip(b: HTMLElement, what: string) {
  const k = keyLabel("ledger");
  setAttr(b, "title", k ? `${what} (${k})` : what);
  setAttr(b, "aria-label", what);
}

/** The folded panel: a chevron that opens it, and the amber count under it. */
function renderRail(panel: HTMLElement) {
  let rail = panel.querySelector<HTMLElement>(".lg-rail");
  if (!rail) {
    const count = h("button", "lg-rail-need");
    (count as HTMLButtonElement).type = "button";
    keepKeys(count);
    count.addEventListener("click", () => {
      flashNext = true;
      toggleLedger();
    });
    rail = h("div", "lg-rail");
    rail.append(foldButton("unfold"), count);
    panel.replaceChildren(rail);
  }
  foldTip(rail.querySelector(".lg-fold")!, t("ledger.show"));
  const count = rail.querySelector<HTMLElement>(".lg-rail-need")!;
  const n = needing(units());
  count.hidden = !n;
  count.textContent = String(n);
  count.title = tn("ledger.tasksNeedYou", n);
  count.setAttribute("aria-label", count.title);
}

/** What the head's scope button says, or null with no workspace open. */
const scopeLabel = () => (workspaceOpen() ? (ledgerAllWork() ? t("ledger.allWork") : workspaceName()) : null);

/** The head's scope button: the workspace's work, or All work. A click switches. */
function scopeButton(b: HTMLElement) {
  const label = scopeLabel();
  setHidden(b, !label);
  if (!label) return;
  const all = ledgerAllWork();
  setText(b, label);
  setAttr(b, "aria-pressed", String(all));
  const name = workspaceName();
  setAttr(b, "title", all ? t("ledger.allWorkTip", { name }) : t("ledger.workspaceTip", { name }));
  setAttr(b, "aria-label", all ? t("ledger.allWorkAria", { name }) : t("ledger.workspaceAria", { name }));
}

/** The head's tabs: the one on screen, and each tab's count. A Host without schedules shows Tasks alone. */
function tabHead(panel: HTMLElement, tasks: number) {
  const on = hostCan("schedules");
  for (const b of panel.querySelectorAll<HTMLElement>(".lg-head .lg-tab")) {
    const id = b.dataset.tab as Tab;
    const shows = id === "tasks" ? !on || tab === "tasks" : on && tab === "schedules";
    b.classList.toggle("on", shows);
    setAttr(b, "aria-pressed", String(shows));
    if (id === "schedules") setHidden(b, !on);
    setText(b.querySelector<HTMLElement>(".lg-tab-n")!, String(id === "tasks" ? tasks : shownSchedules(filter()).length));
  }
}

/** Runs on each render, before the modes: shows, hides and fills the panel. */
export function renderLedger(covered = false) {
  if (covered) {
    const show = wanted() && !folded;
    leavePage(show && scheduleTab() ? series : null);
    drawn = false;
    if (keys && !show) setKeys(false);
    return;
  }
  const panel = document.getElementById("ledger");
  if (!panel) return;
  const show = wanted();
  setHidden(panel, !show);
  if (!show) {
    drawn = false;
    leavePage();
    setKeys(false);
    return;
  }
  panel.classList.toggle("folded", folded);
  if (folded) {
    drawn = false;
    leavePage();
    setKeys(false);
    renderRail(panel);
    return;
  }
  rowContext = presentationKey();
  const sig = JSON.stringify([projectionKey(), rowContext, scopeLabel(), filter(), loaded, error, splitChild(), tab, series, scheduleGeneration, scheduleActGeneration, pageGeneration, scheduleTab() ? [scheduleClock(), S.dataState, S.skiffAgent?.tasks] : "", pageRoute()?.entry, hostCan("schedules")]);
  let list = panel.querySelector<HTMLElement>(".lg-list");
  let need = panel.querySelector<HTMLElement>(".lg-need");
  const fold = panel.querySelector<HTMLElement>(".lg-head .lg-fold");
  if (fold) foldTip(fold, t("ledger.hide"));
  const scope = panel.querySelector<HTMLElement>(".lg-head .lg-scope");
  if (scope) scopeButton(scope);
  if (drawn && list && panel.dataset.sig === sig) return;
  panel.dataset.sig = sig;
  const us = units();
  const x = sections(us);

  if (!list || !need) {
    need = h("button", "lg-need");
    (need as HTMLButtonElement).type = "button";
    need.title = t("ledger.firstNeed");
    need.addEventListener("click", () => flashNeed(panel));
    const head = h("div", "lg-head");
    const fold = foldButton("fold");
    foldTip(fold, t("ledger.hide"));
    const scope = h("button", "lg-scope");
    (scope as HTMLButtonElement).type = "button";
    keepKeys(scope);
    scope.addEventListener("click", () => setLedgerAllWork(!ledgerAllWork()));
    scopeButton(scope);
    const tabs = h("div", "lg-tabs lg-name");
    for (const id of ["tasks", "schedules"] as const) {
      const b = h("button", "lg-tab");
      (b as HTMLButtonElement).type = "button";
      b.dataset.tab = id;
      keepKeys(b);
      b.addEventListener("click", () => setTab(id));
      const word = h("span", "lg-tab-name tab-word", t(id === "tasks" ? "ledger.tabTasks" : "ledger.tabSchedules"));
      word.dataset.w = word.textContent ?? "";
      b.append(tabIcon(id), word, h("span", "lg-tab-n"));
      tabs.append(b);
    }
    const add = h("button", "lg-ico lg-add");
    (add as HTMLButtonElement).type = "button";
    add.innerHTML = ICON.add;
    add.title = t("schedules.new");
    add.setAttribute("aria-label", add.title);
    keepKeys(add);
    add.addEventListener("click", () => openSeries(NEW));
    head.append(tabs, scope, need, add, fold);
    list = h("div", "lg-list");
    list.tabIndex = -1;
    panel.replaceChildren(head, list);
  }
  const n = needing(us);
  setHidden(need, !n);
  tabHead(panel, us.length);
  const onSchedules = scheduleTab();
  // Beside "+" the count stands alone, as on the folded panel: a narrow head has no room for its words.
  const needs = tn("ledger.needsYou", n);
  setText(need, onSchedules ? String(n) : needs);
  need.classList.toggle("bare", onSchedules);
  setAttr(need, "aria-label", needs);
  setAttr(need, "title", onSchedules ? needs : t("ledger.firstNeed"));
  setHidden(panel.querySelector<HTMLElement>(".lg-add")!, !onSchedules);

  const out: HTMLElement[] = [];
  const oldBar = panel.querySelector<HTMLElement>(".sp-bar");
  let bar: HTMLElement | null = null;
  if (onSchedules) {
    // The rows act on the Host they are drawn from.
    const on = pageRoute();
    const c = {
      on,
      act: (s: Schedule, a: ScheduleAct) => void act(s, a, on),
      menu: (s: Schedule, x: number, y: number, all: boolean) => scheduleMenu(s, on, x, y, all),
      unsaved: (s: Schedule) => unsaved(s, on),
      menuOf,
    };
    const page = series ? drawPage(series, { ...c, back: () => openSeries(null), opened: openSeries, owner: filter() ?? "grand" }) : null;
    if (scheduleError) out.push(h("div", "lg-empty", scheduleError));
    if (page) {
      bar = page.bar;
      out.push(page.body);
      if (page.s) {
        out.push(...runRows(page.s, {
          result,
          pane: (r) => {
            const s = r.pane_id ? sessions.get(r.pane_id) : null;
            return s ? () => openPane(s) : null;
          },
        }));
      }
    } else {
      leavePage();
      out.push(...scheduleRows(filter(), { ...c, open: (uid) => openSeries(uid) }));
    }
  } else leavePage();
  // The same bar stays where it is: a move takes the keys from its buttons.
  if (bar !== oldBar) {
    if (bar) list.before(bar);
    oldBar?.remove();
  }
  // A page and the list change places at once. Rows move only inside one of them.
  const move = drawn && loaded && !still() && !!bar === !!oldBar;
  if (!onSchedules && error) out.push(h("div", "lg-empty", error));
  else if (onSchedules) {
    // The schedule rows are in `out` already.
  } else if (!x.working.length && !x.open.length && !x.finished.length && filter() !== null) {
    out.push(h("div", "lg-empty", t("ledger.noWorkIn", { name: scopeName(filter()!) })));
  } else if (!x.working.length && !x.open.length && !x.finished.length && scopeLabel() && !ledgerAllWork()) {
    out.push(h("div", "lg-empty", t("ledger.noWorkHere")));
  }
  for (const [label, part, fin] of [[t("ledger.working"), x.working, false], [t("ledger.open"), x.open, false], [t("ledger.finished"), x.finished, true]] as const) {
    if (!part.length || onSchedules) continue;
    let heading = sectionRows.get(label);
    if (!heading) sectionRows.set(label, heading = h("div", "lg-sec", label));
    out.push(heading);
    for (const u of part) out.push(...unitRows(u, fin));
  }
  const old = [...list.children].filter((r) => !r.classList.contains("ghost")) as HTMLElement[];
  // Rows have one fixed height; section heads and empty messages can have
  // another. Equal slots have equal positions, even if their content changed.
  const slots = (elements: HTMLElement[]) => {
    const slots = new Map<string, string>();
    let rows = 0;
    const heads: string[] = [];
    for (const el of elements) {
      if (el.dataset.key) slots.set(el.dataset.key, JSON.stringify([rows++, heads]));
      else heads.push(el.textContent ?? "");
    }
    return slots;
  };
  const oldSlots = slots(old);
  const nextSlots = slots(out);
  const before = new Map<string, { top?: number; el: HTMLElement }>();
  // Read only rows whose slots changed or which need a departing ghost.
  // All reads precede list writes; animate batches the destination reads.
  if (move) for (const r of old) if (r.dataset.key) {
    const id = r.dataset.key;
    before.set(id, { top: oldSlots.get(id) !== nextSlots.get(id) ? r.offsetTop : undefined, el: r });
  }
  const keep = new Set(out);
  for (const r of old) if (!keep.has(r)) r.remove();
  let at = list.firstElementChild;
  for (const row of out) {
    if (row !== at) list.insertBefore(row, at);
    at = row.nextElementSibling;
  }
  const ids = new Set(out.map((r) => r.dataset.key));
  for (const id of keptRows.keys()) if (!ids.has(id)) keptRows.delete(id);
  if (move) animate(list, before);
  if (keys && !held()) light();
  drawn = loaded;
  if (flashNext) {
    flashNext = false;
    flashNeed(panel);
  }
}

// ── Keys ────────────────────────────────────────────────────────────────────

/** The keys are in the panel. The panel wears the focused pane's line meanwhile. */
let keys = false;

function setKeys(on: boolean) {
  keys = on;
  // One line on screen: Skipper's pane drops its line while the panel has the keys.
  document.body.classList.toggle("ledger-keys", on);
}
/** The lit row's uid. */
let lit: string | null = null;
/** The row that takes the light when the lit one is gone: the next schedule after a delete. */
let litNext: string | null = null;

/** A control of the panel has the keys: a tab, "+", or a field or button of a page. A refresh leaves them there. */
function held(): boolean {
  const el = document.activeElement;
  return !!el && el.matches("button, textarea") && !!document.getElementById("ledger")?.contains(el);
}

const rowEls = () => [...document.querySelectorAll<HTMLElement>("#ledger .lg-list .lg-row[data-key]:not(.ghost)")];

/** Lights the row `lit` names, else the first that needs the person, else the first, and gives it the keys. */
function light() {
  const rs = rowEls();
  for (const r of rs) r.classList.remove("lit");
  // A page is read from its top: no run is lit until an arrow or Tab goes to one.
  if (scheduleTab() && series && !rs.some((x) => x.dataset.key === lit)) return listEl()?.focus({ preventScroll: true });
  const r = rs.find((x) => x.dataset.key === lit) ?? rs.find((x) => !!litNext && x.dataset.key === litNext) ?? rs.find((x) => x.classList.contains("need")) ?? rs[0];
  if (!r) {
    // No schedule yet: the keys stay in the panel, so Tab and Esc work.
    if (scheduleTab()) listEl()?.focus({ preventScroll: true });
    return;
  }
  lit = r.dataset.key!;
  r.classList.add("lit");
  r.focus({ preventScroll: true });
  r.scrollIntoView({ block: "nearest" });
}

function step(dir: 1 | -1) {
  const rs = rowEls();
  if (!rs.length) return;
  const i = rs.findIndex((x) => x.dataset.key === lit);
  lit = rs[i < 0 ? 0 : (i + dir + rs.length) % rs.length].dataset.key!;
  light();
}

/** Ctrl+Shift+Right: the keys go to the panel. A folded panel opens first. */
function enter() {
  if (folded) toggleLedger();
  setKeys(true);
  light();
}

/** Ctrl+Shift+Left or Esc: the keys go back to the Skipper's pane. */
function leave() {
  setKeys(false);
  for (const r of rowEls()) r.classList.remove("lit");
  const s = owner();
  if (s) panes.get(s.id)?.term.focus();
}

/** Tab and Shift+Tab: the panel's tabs, "+", the controls of a page, then the lit row. They stay in the panel. */
function tabTo(dir: 1 | -1) {
  const panel = document.getElementById("ledger");
  if (!panel) return;
  const rs = rowEls();
  const row = rs.find((x) => x.dataset.key === lit) ?? rs[0];
  const stops = [...panel.querySelectorAll<HTMLElement>(".lg-tab, .lg-add, .sp-bar button, .sp :is(button, textarea)")].filter((x) => x.offsetParent && !(x as HTMLButtonElement).disabled);
  if (row) stops.push(row);
  // On a new schedule Create comes after the task, as the person fills the page.
  const go = stops.findIndex((x) => x.matches(".ctl-btn.go"));
  if (go >= 0) stops.push(...stops.splice(go, 1));
  if (!stops.length) return;
  const el = document.activeElement;
  const at = stops.indexOf(el as HTMLElement);
  // From the list itself: the first stop after its top, or the last one before it.
  const after = el ? stops.findIndex((x) => el.compareDocumentPosition(x) & Node.DOCUMENT_POSITION_FOLLOWING) : 0;
  const next = at >= 0 ? at + dir : Math.max(after, 0) - (dir < 0 ? 1 : 0);
  const to = stops[(next + stops.length) % stops.length];
  if (to === row) {
    lit = row!.dataset.key!;
    return light();
  }
  for (const r of rs) r.classList.remove("lit");
  to.focus();
}

/** Plain keys in the panel: the arrows step, Enter clicks, Tab goes to the controls, the menu key opens a schedule's menu, Esc leaves. A page's field keeps its own keys. */
function rowKey(e: KeyboardEvent) {
  if (!keys || e.ctrlKey || e.altKey || e.metaKey || fieldKey(e)) return;
  const r = (e.target as HTMLElement).closest<HTMLElement>(".lg-row[data-key]");
  if (e.key === "ContextMenu" || (e.key === "F10" && e.shiftKey)) {
    if (!menuKey()) return;
  } else if (e.key === "Tab") tabTo(e.shiftKey ? -1 : 1);
  else if (e.shiftKey) return;
  else if (e.key === "ArrowDown" || e.key === "ArrowUp") step(e.key === "ArrowDown" ? 1 : -1);
  else if (scheduleTab() && series && (e.key === "ArrowLeft" || e.key === "Escape")) openSeries(null);
  else if (e.key === "Enter" && r) r.click();
  else if (e.key === "Escape") leave();
  else return;
  e.preventDefault();
}

// The keys left the panel (a click, F6, a pane, an opened row): the light goes.
document.addEventListener("focusin", (e) => {
  if (!keys || document.getElementById("ledger")?.contains(e.target as Node)) return;
  setKeys(false);
  for (const r of rowEls()) r.classList.remove("lit");
});

/**
 * The list keys while the Ledger is on screen, and the maximize key on its lit
 * row. True when the Ledger took the key. From a project or fleet row, Ctrl+Shift+Right keeps its list meaning.
 */
export function ledgerKey(a: Action): boolean {
  if (!ledgerShown()) return false;
  if (keys) {
    if (a === "session-next" || a === "session-prev") step(a === "session-next" ? 1 : -1);
    else if (a === "list-project") leave();
    // Ctrl+Shift+Enter opens the lit row, as Enter does. No pane to maximize from here.
    else if (a === "maximize") rowEls().find((x) => x.dataset.key === lit)?.click();
    else if (a === "project-menu") return menuKey();
    else return a === "list-back";
    return true;
  }
  if (a !== "list-back") return false;
  const el = document.activeElement;
  if (el?.classList.contains("project-pick") || el?.classList.contains("fleet-pick")) return false;
  enter();
  return true;
}
