/**
 * The crew rail: what the tree shows of each crew member, beyond its rows.
 * A project's row is its member head: the Skipper's face, the project's name,
 * what the Skipper works on, and one count. The question of an agent that
 * waits stands at that agent; where its row is out of sight, the same
 * question is pinned over the panes. The foot of the rail opens the Ledger.
 *
 * Only what Skiff knows today: the question is the program's own report
 * (OSC 7501); without one the row says only that the agent waits. The time
 * shows only when this app saw the wait begin (`stateSince`).
 */
import { sessions, stateSince, S } from "../app/state";
import { fitWithLayout } from "../terminal/terminal";
import { askOf, waited } from "./crewAsk";
import { place, shownIds } from "../app/stateQueries";
import { openSkiffAgent, projectSkipperOf, skiffAgentSession } from "../app/skiffAgent";
import { BELL, FAILED, FLAG, SKIFF } from "../appearance/stateIcon";
import { scheduleRender } from "../app/render";
import { t, tn } from "../i18n";
import type { Project, SessionInfo } from "../platform/types";
import { $, h } from "../ui/dom";
import { icon } from "../ui/icons";
import { ledgerFolded, ledgerNeeds, ledgerWorkTitle, scheduleCount, showLedger } from "./ledger";
import { isUnread, taskTitle } from "./model";
import { reported } from "./programStatus";
import { skipperFace } from "./skipperFace";
import { showBeside, splitChild } from "./skipperSplit";
import { projectBadge } from "./tree";
import { revealSession } from "./view";

/** The sessions of a project, its Skipper left out. */
function crewOf(p: Project): SessionInfo[] {
  const out: SessionInfo[] = [];
  for (const s of sessions.values()) if (!s.peek && !s.skipper && !s.coordinator && place(s)?.project === p) out.push(s);
  return out;
}

/** What a member head counts: agents that wait, that are stuck, that work, and turns nobody read. */
function counts(p: Project) {
  let waiting = 0, working = 0, stuck = 0, unread = 0;
  for (const s of crewOf(p)) {
    if (s.state === "waiting") waiting++;
    else if (s.state === "working") reported(s)?.stalled ? stuck++ : working++;
    else if (isUnread(s)) unread++;
  }
  return { waiting, working, stuck, unread };
}

/** What a member head draws, for the signature of its block. */
export function memberSig(p: Project): unknown[] {
  const s = projectSkipperOf(p.name);
  return [counts(p), s ? ledgerWorkTitle(p.name) ?? s.title ?? "" : null, s?.state ?? null];
}

/** The folded member's questions, for the signature of its block: the wait's minute changes it. */
export const asksSig = (p: Project) => crewOf(p).filter((s) => s.state === "waiting").map((s) => [s.id, taskTitle(s), askOf(s), waited(s)]);

const part = (cls: string, paths: string, text: string, title: string) => {
  const el = h("span", cls);
  el.title = title;
  el.append(icon(paths), text);
  return el;
};

/**
 * The inside of a project row: the Skipper's face (a project without one: its
 * letters or icon), the name, what the Skipper works on, and the count at the
 * name's end. One count: stuck first, then the agents at work. A wait and an
 * unread turn show as their marks before it.
 */
export function memberHead(p: Project, name: HTMLElement): HTMLElement[] {
  const sk = projectSkipperOf(p.name);
  const faceBox = h("span", "member-face" + (sk ? "" : " none"));
  if (sk) {
    const face = skipperFace(p.name, 56);
    // The face is the Skipper: a click on it opens its terminal, beside the Skipper on screen.
    faceBox.addEventListener("click", (e) => {
      e.stopPropagation();
      if (!showBeside(sk.id)) revealSession(sk.id);
    });
    faceBox.append(face);
  } else faceBox.append(projectBadge(p));
  const c = counts(p);
  // In the strip the count is one dot at the face.
  const mark = c.waiting ? "wait" : c.stuck ? "stuck" : c.unread ? "unread" : "";
  if (mark) faceBox.dataset.mark = mark;
  const count = h("span", "member-count");
  if (c.waiting) count.append(part("mc-wait", BELL, String(c.waiting), tn("status.waiting", c.waiting)));
  if (c.unread) count.append(part("mc-unread", FLAG, String(c.unread), tn("status.unread", c.unread)));
  if (c.stuck) count.append(part("mc-stuck", FAILED, tn("crew.stuck", c.stuck), t("status.stalled")));
  else if (c.working) count.append(part("mc-work", SKIFF, String(c.working), tn("status.working", c.working)));
  const l1 = h("span", "member-l1");
  l1.append(name, count);
  const text = h("span", "member-text");
  text.append(l1);
  // The Skipper's own title says more only when it is not its name.
  const own = sk?.title?.replace(/^[^\p{L}\p{N}]+/u, "") ?? "";
  const task = sk ? ledgerWorkTitle(p.name) ?? (own === sk.name || own.startsWith(p.name) ? "" : own) : "";
  if (task) text.append(h("span", "member-task", task));
  return [faceBox, text];
}

/** A question at its agent: the title, the time when it is known, and the question when the program reported one. */
export function askRow(s: SessionInfo): HTMLElement {
  const row = h("button", "member-ask");
  row.type = "button";
  row.tabIndex = -1;
  row.dataset.ask = s.id;
  const top = h("span", "ask-top");
  const mark = h("span", "belled");
  mark.append(icon(BELL));
  top.append(mark, h("span", "title", taskTitle(s)), h("span", "time", waited(s)));
  row.append(top);
  const q = askOf(s);
  if (q) row.append(h("span", "ask", q));
  row.addEventListener("click", () => {
    if (!showBeside(s.id)) revealSession(s.id);
  });
  return row;
}

/** Under a folded member: the questions of its agents that wait. Its other work stays in the count. */
export function askRows(p: Project): HTMLElement | null {
  const waiting = crewOf(p).filter((s) => s.state === "waiting");
  if (!waiting.length) return null;
  const box = h("div", "member-asks");
  for (const s of waiting) box.append(askRow(s));
  return box;
}

// ---- The strip: the crew as faces, while an agent's pane is open beside a Skipper's ----

/** The crew folds to faces while the Skipper split shows a child, and comes back when it closes. Keys in the rail bring it back while they are there (CSS). */
export function syncStrip() {
  const on = !!splitChild();
  if (document.body.classList.contains("crew-strip") === on) return;
  document.body.classList.toggle("crew-strip", on);
  // The panes take the room the rail gives, in the same frame.
  fitWithLayout();
}

// ---- The pinned lines: a question whose agent is out of sight ----

let pinnedSig = "";
/** True when the session's row, or its question under a folded member, is in the rail's view. */
function inSight(id: string): boolean {
  if (document.body.classList.contains("crew-strip") && !$("sidebar").matches(":focus-within")) return false;
  const el = document.querySelector<HTMLElement>(`#sidebar-scroll [data-session="${CSS.escape(id)}"], #sidebar-scroll [data-ask="${CSS.escape(id)}"]`);
  if (!el) return false;
  const box = $("sidebar-scroll").getBoundingClientRect(), r = el.getBoundingClientRect();
  return r.bottom > box.top && r.top < box.bottom;
}

/**
 * One line over the panes for each session that waits out of sight: not on
 * screen as a pane, and its row not in the rail's view. The longest known
 * wait first; a wait with no known start after them. Two lines at most, then
 * a count. A line opens its session.
 */
export function renderAsks() {
  const box = document.getElementById("asks");
  if (!box) return;
  startCrewClock();
  const shown = shownIds();
  const list = [...sessions.values()]
    .filter((s) => s.state === "waiting" && !s.peek && !shown.includes(s.id) && !inSight(s.id))
    .sort((a, b) => (stateSince.get(a.id) ?? Infinity) - (stateSince.get(b.id) ?? Infinity));
  const sig = JSON.stringify(list.map((s) => [s.id, taskTitle(s), askOf(s), waited(s), place(s)?.project.name ?? null]));
  if (sig === pinnedSig) return;
  pinnedSig = sig;
  const rows: HTMLElement[] = [];
  for (const s of list.slice(0, 2)) {
    const p = place(s)?.project ?? null;
    const row = h("button", "ask-line");
    row.type = "button";
    row.tabIndex = -1;
    const mark = h("span", "belled");
    mark.append(icon(BELL));
    if (p && projectSkipperOf(p.name)) row.append(skipperFace(p.name, 24));
    else if (s.coordinator) row.append(skipperFace(null, 24));
    else row.append(mark);
    row.append(h("b", "", p ? `${p.name} · ${taskTitle(s)}` : taskTitle(s)), h("span", "ask", askOf(s)), h("span", "time", waited(s)));
    row.addEventListener("click", () => {
      if (!showBeside(s.id)) revealSession(s.id);
    });
    rows.push(row);
  }
  if (list.length > 2) rows.push(h("div", "ask-more", tn("status.waiting", list.length - 2)));
  const was = box.hidden;
  box.hidden = !rows.length;
  box.replaceChildren(...rows);
  if (was !== box.hidden || rows.length) fitWithLayout();
}

// ---- The foot of the rail: Tasks and Schedules open the Ledger ----

let footSig = "";
export function renderRailFoot() {
  const foot = document.getElementById("rail-foot");
  if (!foot) return;
  const needs = ledgerNeeds(), schedules = scheduleCount();
  const sig = JSON.stringify([needs, schedules, !!skiffAgentSession(), ledgerFolded()]);
  if (sig === footSig && foot.childElementCount) return;
  footSig = sig;
  const item = (tab: "tasks" | "schedules", paths: string, label: string, n: number, need = false) => {
    const b = h("button", "rail-link" + (need ? " need" : ""));
    b.type = "button";
    b.tabIndex = -1;
    b.append(icon(paths), h("span", "", label));
    if (n) b.append(h("span", "num", String(n)));
    // The Ledger shows beside a Skipper's pane: the Skiff agent's comes on screen, then the tab.
    b.addEventListener("click", () => {
      if (!skiffAgentSession() || !shownIds().includes(skiffAgentSession()!.id) || S.activeGroup) openSkiffAgent();
      showLedger(tab);
    });
    return b;
  };
  foot.replaceChildren(
    item("tasks", '<path d="m3 17 2 2 4-4"></path><path d="m3 7 2 2 4-4"></path><path d="M13 6h8"></path><path d="M13 12h8"></path><path d="M13 18h8"></path>', t("ledger.tabTasks"), needs, needs > 0),
    item("schedules", '<path d="M16 14v2.2l1.6 1"></path><path d="M16 2v4"></path><path d="M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5"></path><path d="M3 10h5"></path><path d="M8 2v4"></path><circle cx="16" cy="16" r="6"></circle>', t("ledger.tabSchedules"), schedules),
  );
}

// ---- The minute: a wait's time grows while nothing else changes ----

/** Draws the waits' times again each minute, only while a session waits. */
let clock = false;
function startCrewClock() {
  if (clock) return;
  clock = true;
  window.setInterval(() => {
    for (const s of sessions.values()) if (s.state === "waiting" && stateSince.has(s.id)) return scheduleRender("crew");
  }, 60_000);
}
