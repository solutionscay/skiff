/**
 * A split canvas: pick a layout, then an agent or a shell for each pane.
 * The group exists from the first click. Its empty panes are layout leaves
 * with a `slot:` id; skiffd keeps them, so the canvas survives a reload.
 */
import { launchIcon } from "../appearance/agentIcon";
import { newSession } from "../app/daemon";
import { button, h } from "../ui/dom";
import { previewOnScreen } from "../terminal/peek";
import { icon } from "../ui/icons";
import { showError } from "../ui/alerts";
import { autoName, deleteGroup, saveGroup } from "../app/groups";
import { leaf, removePane, replacePane, sessionsOf } from "./layout";

import { render } from "../app/render";
import { collapsed, S, selectedWorktree, sessions } from "../app/state";
import { launchChoices, launchDigit } from "../app/stateQueries";

import type { AgentInfo, Group, Project, Worktree } from "../platform/types";
import { focusPane, showSingle, unfocus } from "./view";

import { filledOf, PRESETS, slotsOf } from "./layoutSlots";
import { t } from "../i18n";

const holding = (id: string) => S.groups.find((g) => sessionsOf(g.layout).includes(id)) ?? null;

/** Slots whose session is being created, with what is starting. */
const starting = new Map<string, string>();
/** Groups whose name follows their agents, with the name given last; a rename stops it. */
const autoNamed = new Map<Group, string>();

/** Make the group now, all panes empty, and show it. */
export function startCanvas(p: Project, w: Worktree, preset: number) {
  S.selectedProject = p.name;
  selectedWorktree.set(p.name, w.path);
  collapsed.delete(w.path);
  S.justAdded = null;
  const g: Group = { id: `tmp-${++S.tmpSeq}`, name: PRESETS[preset].name, layout: PRESETS[preset].make(), focus: null, cwd: w.path };
  S.groups.push(g);
  autoNamed.set(g, g.name);
  saveGroup(g);
  S.activeGroup = g.id;
  S.single = null;
  S.focused = null;
  // The new group is where we are: its row takes the highlight, not the worktree's.
  S.roveKey = g.id;
  S.groupPicked = null;
  render();
  focusFirstSlot();
}

export function focusFirstSlot() {
  requestAnimationFrame(() => {
    if (!previewOnScreen()) document.querySelector<HTMLElement>("#terminal-host .slot button")?.focus();
  });
}

/** Where a group's empty panes start: its own folder, else its first session's. */
export function cwdOf(g: Group): string | null {
  if (g.cwd) return g.cwd;
  const first = sessions.get(filledOf(g.layout)[0]);
  return first?.cwd ?? null;
}

async function fill(id: string, a: AgentInfo | null, body: HTMLElement) {
  const g = holding(id);
  if (!g || starting.has(id)) return;
  starting.set(id, a?.id ?? "shell");
  slotBody(id, body);
  try {
    await newSession(cwdOf(g), a?.command ?? null, a?.id ?? "", a ? "agent" : "shell", { slot: id });
  } catch (e) {
    showError(e);
  } finally {
    starting.delete(id);
    if (body.isConnected && holding(id)) slotBody(id, body);
  }
}

/** newSession calls this once the session exists. False: the slot is gone; the session stays loose. */
export function placeInSlot(id: string, session: string): boolean {
  const g = holding(id);
  if (!g) return false;
  g.layout = replacePane(g.layout, id, () => leaf(session));
  if (autoNamed.get(g) === g.name) {
    g.name = autoName(filledOf(g.layout));
    autoNamed.set(g, g.name);
  }
  saveGroup(g);
  if (g.id !== S.activeGroup) return true;
  if (slotsOf(g.layout).length) {
    // Keys stay on the canvas until every pane has an agent.
    S.focused = session;
    g.focus = session;
    render();
    focusFirstSlot();
  } else {
    focusPane(session);
  }
  return true;
}

function removeSlot(id: string) {
  const g = holding(id);
  if (!g) return;
  const l = removePane(g.layout, id);
  if (l && sessionsOf(l).length >= 2) {
    g.layout = l;
    saveGroup(g);
    render();
    if (!slotsOf(l).length && S.focused) focusPane(S.focused);
    return;
  }
  // One pane left is not a split.
  const active = g.id === S.activeGroup;
  deleteGroup(g);
  const rest = filledOf(l);
  if (!active) return render();
  if (rest.length) showSingle(rest[0]);
  else unfocus();
}

/** An empty pane: Shell, then every enabled agent, as a grid of flush tiles, left to right, then down. Digits pick. */
export function slotBody(id: string, body: HTMLElement) {
  const box = h("div", "slot");
  box.dataset.slot = id;
  const pending = starting.get(id);
  if (pending) {
    box.append(h("div", "slot-wait", t("pane.starting", { name: pending })));
    return void body.replaceChildren(box);
  }
  const grid = h("div", "slot-grid");
  launchChoices().forEach((a, i) => {
    const name = a ? a.id : "shell";
    const b = button("slot-tile", "", () => void fill(id, a, body));
    b.title = `${name}\n${a?.command ?? "$SHELL"}`;
    b.append(h("span", "slot-key mono", launchDigit(i)), launchIcon(a, 32), h("span", "slot-name", name));
    grid.appendChild(b);
  });
  box.append(grid);
  box.addEventListener("keydown", (e) => {
    const bs = [...grid.querySelectorAll<HTMLButtonElement>("button")];
    const i = bs.indexOf(document.activeElement as HTMLButtonElement);
    const cols = Number(grid.dataset.cols) || 1;
    const slots = [...document.querySelectorAll<HTMLElement>("#terminal-host .slot")];
    const k = slots.indexOf(box);
    const toSlot = (n: number) => slots[(n + slots.length) % slots.length]?.querySelector<HTMLElement>("button")?.focus();
    // Up and Down keep the column. Down into the short last row lands on its last tile.
    const vertical = (d: number) => {
      if (i < 0) return bs[0]?.focus();
      const row = Math.floor(i / cols) + d;
      if (row < 0 || row * cols >= bs.length) return;
      bs[Math.min(row * cols + (i % cols), bs.length - 1)]?.focus();
    };
    if (/^[1-9]$/.test(e.key)) bs[Number(e.key) - 1]?.click();
    else if (e.key === "ArrowRight") bs[(i + 1) % bs.length]?.focus();
    else if (e.key === "ArrowLeft") bs[(i - 1 + bs.length) % bs.length]?.focus();
    else if (e.key === "ArrowDown") vertical(1);
    else if (e.key === "ArrowUp") vertical(-1);
    else if (e.key === "Tab") toSlot(k + (e.shiftKey ? -1 : 1));
    else if (e.key === "Delete") removeSlot(id);
    else return;
    e.preventDefault();
    e.stopPropagation();
  });
  body.replaceChildren(box);
  fitSlot(box, grid);
  new ResizeObserver((_, ro) => (box.isConnected ? fitSlot(box, grid) : ro.disconnect())).observe(box);
}

/** Tile sizes, at zoom 1: the tallest tile, the shortest full tile (icon over name), and a short tile (icon beside name). */
const TILE_MAX = 150, TILE_FULL = 80, TILE_SHORT = 40;

/** Pick the columns for the pane's size. Every choice shows without a scroll where it can: the tile must hold its
 *  name on one line. Of the splits that fit, the one with the most nearly square tiles and the fewest empty cells wins.
 *  Panes of one size get the same split, so their tile lines align. */
function fitSlot(box: HTMLElement, grid: HTMLElement) {
  const tiles = [...grid.querySelectorAll<HTMLElement>(".slot-tile")];
  const W = box.clientWidth, H = box.clientHeight;
  const n = tiles.length;
  if (!n || !W || !H) return;
  const u = parseFloat(getComputedStyle(box).getPropertyValue("--zoom")) || 1;
  // The longest name, in each tile's font. A full tile pads it by 8 each side; a short tile adds the number,
  // the icon and their gaps (22 + 16 + 6 + 6). One pixel spare for rounding.
  const longest = () => Math.max(...tiles.map((b) => b.querySelector<HTMLElement>(".slot-name")!.scrollWidth));
  grid.classList.add("short");
  const shortW = longest() + 51 * u;
  grid.classList.remove("short");
  const fullW = longest() + 17 * u;
  type Fit = { cols: number; rows: number; h: number; short: boolean; cost: number };
  let best: Fit | null = null;
  for (let cols = 1; cols <= n; cols++) {
    const rows = Math.ceil(n / cols);
    const w = (W - (cols - 1)) / cols;
    const h = Math.floor(Math.min((H - rows) / rows, TILE_MAX * u));
    const short = h < TILE_FULL * u;
    if (h < TILE_SHORT * u || w < (short ? shortW : fullW)) continue;
    // Tiles a bit wider than tall read best; a short tile is a last resort.
    const cost = Math.abs(Math.log(w / h / 1.25)) + (rows * cols - n) / n + (short ? 2 : 0);
    if (!best || cost < best.cost) best = { cols, rows, h, short, cost };
  }
  if (!best) {
    // Nothing fits: short tiles, as many columns as hold a name, and the pane scrolls.
    const cols = Math.max(1, Math.min(n, Math.floor((W + 1) / (shortW + 1))));
    best = { cols, rows: Math.ceil(n / cols), h: Math.round(TILE_SHORT * u), short: true, cost: 0 };
  }
  const { cols, rows, h: th, short } = best;
  grid.dataset.cols = String(cols);
  grid.classList.toggle("short", short);
  grid.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
  grid.style.gridTemplateRows = `repeat(${rows}, ${th}px)`;
  grid.style.setProperty("--ico", `${Math.round(short ? 16 * u : Math.min(36 * u, Math.max(20 * u, th * 0.3)))}px`);
  // The short last row: empty cells of the ground, so the grid stays one rectangle.
  grid.querySelectorAll(".slot-empty").forEach((x) => x.remove());
  for (let i = n; i < rows * cols; i++) grid.appendChild(h("div", "slot-empty"));
}

/** The head of an empty pane: what it is, and × to drop it. */
export function slotHead(id: string, head: HTMLElement) {
  if (head.dataset.sig === "slot") return;
  head.dataset.sig = "slot";
  head.replaceChildren(h("span", "title dim", t("pane.startSession")));
  const x = button("head-btn", "", () => removeSlot(id));
  x.title = t("pane.remove");
  x.setAttribute("aria-label", x.title);
  x.appendChild(icon('<path d="M6 6l12 12M18 6L6 18"></path>'));
  head.appendChild(x);
}
