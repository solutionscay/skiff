/** The Skiff agent row and the Project and Fleet Skipper rows. */
import { agentIcon, launchIcon } from "../appearance/agentIcon";
import { agentName, scopeName } from "./model";
import { faceSig, skipperFace } from "./skipperFace";
import type { Project, SessionInfo } from "../platform/types";
import { h } from "../ui/dom";
import { rowMenu, skiffAgentMenu } from "./menus";
import { clearSelection, keepRow } from "./selection";
import { stateIcon } from "../appearance/stateIcon";
import { DEFAULT_ACCENT, S } from "../app/state";
import { revealSession } from "./view";
import { showBeside } from "./skipperSplit";
import { rollCounts } from "./tree";
import { ledgerCounts, ledgerNeeds, ledgerWorkTitle } from "./ledger";
import { projectSkipperOf, projectWatch, openSkiffAgent, SKIFF_AGENT_KEY, skiffAgentChoice, skiffAgentName, skiffAgentSession, skiffWatch, skipperWord } from "../app/skiffAgent";
import { tally } from "../diagnostics/stalls";
import { t, tn } from "../i18n";

/**
 * The row's state mark. An idle row with an unread mark shows its title in
 * bold. A class does this, not `:has(.unread)`: WebKit and Chromium restyle
 * every row title on any change under a `:has()` rule.
 */
function unreadMark(row: HTMLElement, s: SessionInfo): HTMLElement {
  const mark = stateIcon(s);
  if (s.state === "idle" && mark.classList.contains("unread")) row.classList.add("unread-row");
  return mark;
}

/** Show the watcher's state on a Skipper row. */
function watchStyle(row: HTMLElement, s: SessionInfo, watch: ReturnType<typeof skiffWatch>, missingIsError: boolean) {
  if (watch.state === "runs") row.classList.add("watch-on");
  if (watch.state === "runs" && s.state === "idle" && (s.watch?.follows?.length ?? 0) > 0) {
    row.classList.add("watch-turn");
    // Keep the animation phase when the row is rebuilt.
    row.style.setProperty("--turn-delay", `${-(performance.now() % 8000)}ms`);
  }
  if (watch.state === "failed" || (missingIsError && watch.state === "missing")) row.classList.add("watch-error");
  if (watch.text) row.title = watch.text;
}

function appendNeeds(row: HTMLElement, count: number) {
  if (!count) return;
  const c = h("span", "ledger-count", String(count));
  c.title = tn("ledger.tasksNeedYou", count);
  row.append(c);
}

/**
 * The Skiff agent: one fixed row above the projects, with its name from
 * Settings, its agent's glyph and title, and its state mark. Its session is
 * left out of the tree below. With no session, a click or Enter starts one.
 */
export function skiffAgentRow(): HTMLElement {
  const s = skiffAgentSession();
  const name = skiffAgentName();
  const row = h("button", "session-row skiff-agent-row" + (s ? ` st-${s.state}` : "") + (s && S.selection.includes(s.id) ? " selected" : ""));
  row.type = "button";
  row.style.setProperty("--pc", DEFAULT_ACCENT);
  if (!s) {
    const a = skiffAgentChoice();
    row.dataset.key = SKIFF_AGENT_KEY;
    row.setAttribute("aria-label", t("sidebar.agentOff", { name }));
    row.append(skipperFace(null, 56), launchIcon(a), h("span", "skiff-agent-name", name), h("span", "title", a ? t("sidebar.agentStart", { agent: a.id }) : t("sidebar.noAgentOn")));
    row.addEventListener("click", () => {
      // The row is current before the start: newSession shows the pane only if
      // the current row has not moved while the agent starts.
      keepRow(SKIFF_AGENT_KEY);
      openSkiffAgent();
    });
    row.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      skiffAgentMenu(null, e.clientX, e.clientY);
    });
    return row;
  }
  row.dataset.session = s.id;
  // The agent icon shows the watcher: teal while it runs, and slowly turning
  // while the agent is idle and the watcher follows a pane with an open ledger
  // task, so the turn means "watching work". An older watcher does not say
  // what it follows: still. Red while none runs or the last line failed.
  const watch = skiffWatch(s);
  watchStyle(row, s, watch, true);
  const vars = { name, title: s.title ?? agentName(s), state: t(`state.${s.state}`), watch: watch.text };
  row.setAttribute("aria-label", watch.text ? t("sidebar.agentLabelWatch", vars) : t("sidebar.agentLabel", vars));
  // Its face, 24 px and centered on the row, then the agent icon with the watcher. The state mark is at the row's end.
  // The title shows only when it says more than the name.
  const own = s.title?.replace(/^[^\p{L}\p{N}]+/u, "") ?? "";
  row.append(skipperFace(null, 56), agentIcon(s), h("span", "skiff-agent-name", name), h("span", "title", own === name ? "" : own));
  // One amber count, only while ledger tasks need the person.
  const needs = ledgerNeeds();
  appendNeeds(row, needs);
  row.append(unreadMark(row, s));
  row.addEventListener("click", () => {
    clearSelection();
    openSkiffAgent();
  });
  row.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    rowMenu(s, e.clientX, e.clientY);
  });
  return row;
}

/** What a project's or a fleet's Skipper row shows, for the block's signature. */
export function skipperSig(scope: string) {
  const s = projectSkipperOf(scope);
  if (!s) return null;
  return [s.id, s.state, S.selection.includes(s.id), ledgerCounts(scope), ledgerWorkTitle(scope), s.watch ?? null, s.title ?? null, s.unread ?? false, faceSig(scope)];
}

/**
 * An open project's Skipper row changes with its state, its watcher and its
 * Ledger counts. A kept block rebuilds that row alone.
 */
export function syncSkipperRow(block: HTMLElement, p: Project, before: () => void): HTMLElement {
  const s = projectSkipperOf(p.name);
  const old = block.querySelector<HTMLElement>(":scope > .tree-kids > .project-skipper-row");
  if (!s || !old) return block;
  const sig = JSON.stringify(skipperSig(p.name));
  if (block.dataset.skipper === sig) return block;
  block.dataset.skipper = sig;
  tally("sidebar.row");
  before();
  old.replaceWith(projectSkipperRow(p.name, s));
  return block;
}

/**
 * A project or fleet Skipper: the first row of its project block, or the
 * first row under its fleet head. Its agent icon, "Skipper", the title of
 * its work, and the amber and blue counts of the tasks it owns. Its session
 * is left out of the tree below.
 */
export function projectSkipperRow(scope: string, s: SessionInfo): HTMLElement {
  const name = skipperWord();
  const row = h("button", "session-row project-skipper-row" + ` st-${s.state}` + (S.selection.includes(s.id) ? " selected" : ""));
  row.type = "button";
  row.dataset.session = s.id;
  // Its own watcher, as on the Skiff agent's row: teal while it runs, turning
  // while the Skipper is idle and the watcher follows a pane with an open
  // task of this project, red when its last line failed.
  const watch = projectWatch(s);
  watchStyle(row, s, watch, false);
  const title = ledgerWorkTitle(scope) ?? s.title?.replace(/^[^\p{L}\p{N}]+/u, "") ?? "";
  const { need, working } = ledgerCounts(scope);
  const vars = { scope: scopeName(scope), skipper: name, title: title || t(`state.${s.state}`), watch: watch.text };
  row.setAttribute("aria-label", watch.text ? t("sidebar.skipperLabelWatch", vars) : t("sidebar.skipperLabel", vars));
  row.append(skipperFace(scope, 20), agentIcon(s), h("span", "skiff-agent-name", name), h("span", "title", title));
  // Its tasks an agent is on: the blue count. The bell is for a waiting session only.
  const roll = rollCounts(0, working);
  if (roll) row.append(roll);
  // One amber count, only while its ledger tasks need the person, as on the Skiff agent's row.
  appendNeeds(row, need);
  row.append(unreadMark(row, s));
  row.addEventListener("click", () => {
    clearSelection();
    // Beside the Skipper on screen, as the split does; else alone.
    if (!showBeside(s.id)) revealSession(s.id);
    requestAnimationFrame(() => keepRow(s.id));
  });
  row.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    rowMenu(s, e.clientX, e.clientY);
  });
  return row;
}
