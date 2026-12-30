/**
 * The Children dock: the Skipper split's children as a grid of cards, docked
 * between the Skipper's pane and the child pane. It is not a pane: it belongs
 * to the split and goes when the split closes.
 *
 * The child's title in its head opens and closes it; × closes it. It stays
 * open while the child changes. With the keys, typing filters the cards by
 * name, arrows move the lit card, Enter or a click shows that child and gives
 * it the keys, and Esc clears the filter, then closes the dock.
 */
import { agentIcon, agentKind } from "../appearance/agentIcon";
import { stateIcon } from "../appearance/stateIcon";
import { render } from "../app/renderRequest";
import { sessions } from "../app/state";
import { accent, place, skipperSplit, viewLayout } from "../app/stateQueries";
import { t } from "../i18n";
import { host } from "../terminal/terminalHost";
import { button, h } from "../ui/dom";
import { icon } from "../ui/icons";
import { sessionsOf } from "./layout";
import { taskTitle } from "./model";
import { showChild, splitChildren } from "./skipperSplit";
import { focusPane } from "./view";

/** Logical px: a card column, and the split width that holds two columns. */
const COLUMN = 265;
const TWO_COLUMNS = 1120;

let open = false;
let query = "";
/** The card the keys are on. */
let lit: string | null = null;
/** The child the dock last saw, so the lit card follows a child shown from elsewhere. */
let seen: string | null = null;
let sig = "";
let cols = 2;
/** Card ids in grid order, as drawn. */
let order: string[] = [];

const el = h("div", "child-dock");
el.tabIndex = -1;
el.setAttribute("role", "region");
const head = h("div", "dock-head");
const grid = h("div", "dock-grid");
grid.dataset.scroll = "1";
grid.setAttribute("role", "listbox");
el.append(head, grid);

/** True while the dock shows: open, with the Skipper and its child both on screen. */
export function dockShown(): boolean {
  const sp = skipperSplit();
  if (!open || !sp) return false;
  const ids = sessionsOf(viewLayout());
  return ids.includes(sp.skipper) && ids.includes(sp.child);
}

/** The child's title: opens the dock with the keys, or closes it. */
export function toggleDock() {
  if (dockShown()) return closeDock();
  if (!skipperSplit()) return;
  open = true;
  query = "";
  lit = skipperSplit()?.child ?? null;
  render();
  requestAnimationFrame(() => {
    if (el.isConnected) el.focus({ preventScroll: true });
    scrollToLit();
  });
}

/** Closes the dock. The keys it had go to the child's terminal. */
export function closeDock() {
  const keys = el.contains(document.activeElement);
  open = false;
  query = "";
  const child = skipperSplit()?.child;
  if (keys && child) return focusPane(child);
  render();
}

/** What the layout docks, and where: the dock beside the child pane, else null. Runs on every layout sync. */
export function dockView(): { session: string; el: HTMLElement } | null {
  const sp = skipperSplit();
  if (!sp) {
    // The dock belongs to the split: the next split opens with it closed.
    open = false;
    query = "";
    return null;
  }
  if (!dockShown()) return null;
  watch();
  size();
  draw(sp.child);
  return { session: sp.child, el };
}

/** Two columns of 265 logical px on a wide split; one on a narrow one, never more than a third of the split. */
function size() {
  const zoom = parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--zoom")) || 1;
  const w = host.clientWidth;
  cols = w >= TWO_COLUMNS * zoom ? 2 : 1;
  const d = cols === 2 ? 2 * COLUMN * zoom : Math.min(COLUMN * zoom, Math.floor(w / 3));
  host.style.setProperty("--dock-w", `${Math.round(d)}px`);
  el.classList.toggle("one", cols === 1);
}

let watching = false;
/** The window or the side panels change the split's width: the dock takes its new size. */
function watch() {
  if (watching) return;
  watching = true;
  new ResizeObserver(() => {
    if (el.isConnected) size();
  }).observe(host);
}

function matches(id: string): boolean {
  const s = sessions.get(id);
  return !!s && (!query || taskTitle(s).toLowerCase().includes(query.toLowerCase()));
}

function draw(child: string) {
  const list = splitChildren().filter((c) => sessions.has(c.id));
  const shown = list.filter((c) => matches(c.id));
  order = shown.map((c) => c.id);
  // A child shown from elsewhere takes the lit card. A lit card that left, or that the filter hides, gives way.
  if (child !== seen) {
    seen = child;
    lit = child;
  }
  if (!lit || !order.includes(lit)) lit = order.includes(child) ? child : order[0] ?? null;
  const next = JSON.stringify([
    query, lit, child, list.length,
    shown.map((c) => {
      const s = sessions.get(c.id)!;
      return [c.id, c.title, taskTitle(s), s.state, s.unread, s.exit_code, s.agent_exit, s.role, agentKind(s)];
    }),
  ]);
  if (next === sig) return;
  sig = next;
  const name = query ? `${t("pane.children")}: ${query}` : t("pane.children");
  el.setAttribute("aria-label", t("pane.children"));
  const at = sessions.get(child);
  el.style.setProperty("--pc", accent((at && place(at))?.project));
  const x = button("dock-close", "", closeDock);
  x.title = t("pane.closeChildren");
  x.setAttribute("aria-label", t("pane.closeChildren"));
  x.appendChild(icon('<path d="M6 6l12 12M18 6L6 18"></path>'));
  head.replaceChildren(h("span", "dock-title", name), h("span", "dock-count", String(query ? shown.length : list.length)), h("span", "head-gap"), x);
  grid.replaceChildren(...shown.map((c) => card(c.id, c.title, child)));
  if (!shown.length) grid.append(h("div", "dock-empty", t("switcher.noMatch")));
}

function card(id: string, task: string, child: string): HTMLElement {
  const s = sessions.get(id)!;
  const b = button("dock-card", "", () => pick(id));
  b.tabIndex = -1;
  b.dataset.child = id;
  b.setAttribute("role", "option");
  b.setAttribute("aria-selected", String(id === child));
  b.classList.toggle("sel", id === child);
  b.classList.toggle("lit", id === lit);
  b.classList.toggle("st-waiting", s.state === "waiting");
  b.classList.toggle("st-done", s.state === "done");
  const top = h("span", "dock-line");
  top.append(agentIcon(s), h("span", "dock-name", taskTitle(s)), stateIcon(s));
  b.append(top);
  // A shell has no task line.
  if (task && s.role !== "shell") b.append(h("span", "dock-task", task));
  b.title = task ? `${taskTitle(s)}\n${task}` : taskTitle(s);
  return b;
}

/** Shows the child and gives its terminal the keys. The dock stays open, with every child. */
function pick(id: string) {
  if (!sessions.has(id)) return render();
  lit = id;
  query = "";
  if (skipperSplit()?.child === id) return focusPane(id);
  showChild(id, true);
}

function scrollToLit() {
  grid.querySelector<HTMLElement>(".dock-card.lit")?.scrollIntoView({ block: "nearest" });
}

function move(by: number) {
  if (!order.length) return;
  const i = lit ? order.indexOf(lit) : -1;
  const next = i < 0 ? 0 : Math.max(0, Math.min(order.length - 1, i + by));
  lit = order[next];
  for (const c of grid.querySelectorAll<HTMLElement>(".dock-card")) c.classList.toggle("lit", c.dataset.child === lit);
  sig = "";
  scrollToLit();
}

el.addEventListener("keydown", (e) => {
  if (e.defaultPrevented) return;
  const plain = !e.ctrlKey && !e.metaKey && !e.altKey;
  // Plain keys stop here, so none reaches a terminal. App keys ran before.
  if (e.key === "Tab" || e.key === "F6" || !plain) return;
  e.preventDefault();
  e.stopPropagation();
  switch (e.key) {
    case "ArrowLeft": return move(-1);
    case "ArrowRight": return move(1);
    case "ArrowUp": return move(-cols);
    case "ArrowDown": return move(cols);
    case "Home": return move(-order.length);
    case "End": return move(order.length);
    case "PageUp": return move(-cols * Math.max(1, Math.floor(grid.clientHeight / rowHeight())));
    case "PageDown": return move(cols * Math.max(1, Math.floor(grid.clientHeight / rowHeight())));
    case "Enter": if (lit) pick(lit); return;
    case "Escape":
      if (!query) return closeDock();
      query = "";
      return render();
    case "Backspace":
      if (!query) return;
      query = query.slice(0, -1);
      return render();
  }
  if (e.key.length === 1 && (e.key !== " " || query)) {
    query += e.key;
    render();
  }
});

const rowHeight = () => grid.querySelector<HTMLElement>(".dock-card")?.offsetHeight || 50;

// A press on the dock gives it the keys; a press on a card shows that child on click.
el.addEventListener("mousedown", (e) => {
  if (e.button !== 0) return;
  if ((e.target as Element).closest("button")) return;
  e.preventDefault();
  el.focus({ preventScroll: true });
});
el.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  e.stopPropagation();
});
// The lit card shows only while the dock has the keys.
el.addEventListener("focusin", () => el.classList.add("keys"));
el.addEventListener("focusout", (e) => {
  if (!el.contains(e.relatedTarget as Node | null)) el.classList.remove("keys");
});
