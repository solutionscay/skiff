/** Pointer pan, zoom and selection on the board. */
import type { BoardState } from "../missionControl";
import * as G from "../missionLayout";
import { ctxMenu } from "../../ui/contextMenu";
import { closeMission, goToSession } from "../missionMotion";
import { type Action, actionFor } from "../../app/keys";
import { settings } from "../../app/panels";
import { openSkiffAgent, skiffAgentSession } from "../../app/skiffAgent";
import { t, upper } from "../../i18n";

export interface Pan {
  x: number;
  y: number;
  /** The card or face under the pointer, for the click. */
  id: string | null;
  /** The cluster whose head is under the pointer. */
  head: string | null;
  moved: boolean;
  vx: number;
  vy: number;
}

export function attachPointer(missionState: BoardState, canvas: HTMLElement, root: HTMLElement, hooks: {
  light: (id: string | null, pan?: boolean) => void; go: () => void;
  applyView: () => void; zoomBy: (factor: number, x?: number, y?: number) => void;
}) {
  const { light, go, applyView, zoomBy } = hooks;
  canvas.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    const t = e.target as Element;
    const tick = t.closest<HTMLElement>(".mission-tick");
    if (tick?.dataset.id) {
      light(tick.dataset.id);
      return;
    }
    // A face is its window.
    const id = t.closest<HTMLElement>(".mission-card, .mission-face")?.dataset.id ?? null;
    const head = t.closest(".mission-cluster-head")?.closest<HTMLElement>(".mission-cluster")?.dataset.id ?? null;
    missionState.pan = { x: e.clientX, y: e.clientY, id, head, moved: false, vx: missionState.view.x, vy: missionState.view.y };
    canvas.setPointerCapture(e.pointerId);
    canvas.classList.add("panning");
    e.preventDefault();
  });
  canvas.addEventListener("pointermove", (e) => {
    if (!missionState.pan) return;
    const dx = e.clientX - missionState.pan.x;
    const dy = e.clientY - missionState.pan.y;
    if (!missionState.pan.moved && Math.hypot(dx, dy) < 4) return;
    missionState.pan.moved = true;
    missionState.view.x = missionState.pan.vx + dx;
    missionState.view.y = missionState.pan.vy + dy;
    applyView();
  });
  const endPan = (e: PointerEvent) => {
    if (!missionState.pan) return;
    canvas.classList.remove("panning");
    const d = missionState.pan;
    missionState.pan = null;
    if (d.moved || e.type === "pointercancel") return;
    root.focus();
    // A cluster is no stop: its head lights its first card.
    if (d.head) {
      const c = missionState.placed.clusters.get(d.head);
      return c ? light(G.navNearest(missionState.placed.cards, c, c), false) : undefined;
    }
    if (!d.id) return;
    light(d.id, false);
    go();
  };
  canvas.addEventListener("pointerup", endPan);
  canvas.addEventListener("pointercancel", endPan);
  // The wheel pans. With Ctrl, it zooms at the pointer. Shift+wheel pans sideways.
  canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const r = canvas.getBoundingClientRect();
      if (e.ctrlKey || e.metaKey) zoomBy(Math.exp(-e.deltaY * 0.0015), e.clientX - r.left, e.clientY - r.top);
      else {
        missionState.view.x -= e.shiftKey ? e.deltaY : e.deltaX;
        missionState.view.y -= e.shiftKey ? 0 : e.deltaY;
        applyView();
      }
    },
    { passive: false },
  );
  canvas.addEventListener("mousemove", (e) => {
    if (missionState.pan) return;
    const at = `${e.clientX},${e.clientY}`;
    if (at === missionState.pointer) return;
    missionState.pointer = at;
    const el = (e.target as Element).closest<HTMLElement>(".mission-card, .mission-face");
    if (el?.dataset.id && el.dataset.id !== missionState.lit) light(el.dataset.id, false);
  });


  }

  export function createNavigation(missionState: BoardState, dom: { canvas: HTMLElement; world: HTMLElement; zoomLevel: HTMLElement; zoomBar: HTMLElement; find: HTMLElement; root: HTMLElement }, hooks: {
    open: (id: string, max: boolean) => void; appZoom: () => number; zoomBtn: (text: string, title: string, run: () => void) => HTMLElement;
    drawTicks: () => void; drawPanel: () => void; read: () => Promise<void>;
}) {
  const { canvas, world, zoomLevel, zoomBar, find, root } = dom;
  const { appZoom, zoomBtn, drawTicks, drawPanel, read } = hooks;
  function applyView() {
    world.style.transform = `translate(${missionState.view.x}px, ${missionState.view.y}px) scale(${missionState.view.z})`;
    zoomLevel.textContent = `${Math.round((missionState.view.z / appZoom()) * 100)}%`;
    drawTicks();
  }

  function fit() {
    missionState.view = G.fitView(G.bounds(missionState.placed), canvas.clientWidth, canvas.clientHeight, 24 * appZoom());
    missionState.view.z = Math.min(missionState.view.z, appZoom());
    const b = G.bounds(missionState.placed);
    missionState.view.x = (canvas.clientWidth - b.w * missionState.view.z) / 2 - b.x * missionState.view.z;
    missionState.view.y = (canvas.clientHeight - b.h * missionState.view.z) / 2 - b.y * missionState.view.z;
    applyView();
  }

  /** The whole graph, then closer on the lit card when the fit is small. */
  function openView() {
    fit();
    const z = appZoom();
    if (missionState.view.z >= 0.85 * z) return;
    const r = rectOf(missionState.lit);
    if (!r) return;
    missionState.view = G.centerOn({ ...missionState.view, z: 0.85 * z }, r, canvas.clientWidth, canvas.clientHeight);
    missionState.view.y = Math.min(24, missionState.view.y);
    applyView();
  }

  function zoomBy(f: number, px = canvas.clientWidth / 2, py = canvas.clientHeight / 2) {
    const z = appZoom();
    const next = G.zoomView({ ...missionState.view, z: missionState.view.z / z }, f, px, py);
    missionState.view = { ...next, z: next.z * z };
    applyView();
  }

  /** Where `id` is on the canvas: its card or cluster. */
  function rectOf(id: string | null): G.Rect | null {
    if (!id) return null;
    const stand = missionState.placed.cards.has(id) || missionState.placed.clusters.has(id) ? id : null;
    return stand ? (missionState.placed.cards.get(stand) ?? missionState.placed.clusters.get(stand) ?? null) : null;
  }

  /** Brings `id` into view when it is out of it. */
  function panTo(id: string | null) {
    const r = rectOf(id);
    if (!r || G.inView(missionState.view, r, canvas.clientWidth, canvas.clientHeight)) return;
    missionState.view = G.centerOn(missionState.view, r, canvas.clientWidth, canvas.clientHeight);
    applyView();
  }

  zoomBar.append(zoomBtn("−", t("mission.zoomOut", { key: "-" }), () => zoomBy(1 / 1.2)), zoomBtn("+", t("mission.zoomIn", { key: "=" }), () => zoomBy(1.2)), zoomBtn("⌂", t("mission.fitTip", { key: "Home" }), fit), zoomLevel);

  // ---- The light, and the moves ----

  /** `pan`: bring the card into view, for keys. The pointer is already on it. */
  function light(id: string | null, pan = true, readScreen = true) {
    if (!id || !missionState.cards.has(id)) return;
    missionState.lit = id;
    for (const [k, el] of missionState.cards) el.classList.toggle("lit", k === id);
    for (const [k, el] of missionState.clusters) el.classList.toggle("lit", k === id);
    for (const el of world.querySelectorAll(".mission-face")) el.classList.toggle("lit", (el as HTMLElement).dataset.id === id);
    find.style.setProperty("--pc", missionState.cards.get(id)?.style.getPropertyValue("--pc") ?? missionState.clusters.get(id)?.style.getPropertyValue("--pc") ?? "");
    if (pan) panTo(id);
    drawPanel();
    if (readScreen) void read();
  }

  /** The next waiting card after the lit one, around the board. */
  function nextWaitingCard(): string | null {
    const ids = [...missionState.cards].filter(([, el]) => el.classList.contains("waiting")).map(([id]) => id);
    if (!ids.length) return null;
    const i = ids.indexOf(missionState.lit ?? "");
    return ids[(i + 1) % ids.length];
  }

  /** The lit card's session. `null` with nothing to go to. */
  function litSession(): string | null {
    const id = missionState.lit;
    return id && missionState.cards.has(id) ? id : null;
  }

  /** To the lit card's session, maximized or not. */
  function go(max = false) {
    const id = litSession();
    if (id) hooks.open(id, max);
  }

  /** The board menu: the layout as a whole. */
  function openMenu() {
    const at = missionState.cards.get(missionState.lit ?? "") ?? missionState.clusters.get(missionState.lit ?? "");
    const r = (at ?? canvas).getBoundingClientRect();
    const back = () => requestAnimationFrame(() => root.focus());
    ctxMenu.open(
      r.left,
      at ? r.bottom : r.top,
      upper(t("cmd.missionControl")),
      [
        { label: t("mission.fit"), hint: "Home", run: () => (fit(), back()) },
      ],
      back,
    );
  }


    return { applyView, fit, openView, zoomBy, light, nextWaitingCard, go, openMenu };
  }

  export function createKeyboard(missionState: BoardState, dom: { root: HTMLElement; find: HTMLElement; search: HTMLInputElement }, hooks: {
    missionOpen: () => boolean; light: (id: string | null, pan?: boolean) => void; go: (max?: boolean) => void;
    fit: () => void; zoomBy: (factor: number) => void; draw: () => void;
    nextWaitingCard: () => string | null; togglePanel: () => void; openMenu: () => void;
    toggleView: () => void; recorder: (cmd: G.BoardCommand) => boolean;
}) {
  const { root, find, search } = dom;
  const { missionOpen, light, go, fit, zoomBy, draw, nextWaitingCard, togglePanel, openMenu } = hooks;
  /** The line that a run of arrow moves keeps, from the card it lit: Up/Down keep the column, Left/Right the row. */
  let line: { id: string; x: number; y: number } | null = null;

  /** An arrow: the nearest card that way on the board. At the edge, the light stays. */
  function move(dir: G.Dir) {
    const cards = missionState.placed.cards;
    const r = cards.get(missionState.lit ?? "");
    if (!r) return light(G.navNearest(cards, { x: 0, y: 0 }));
    const at = line?.id === missionState.lit ? line : { x: r.x + r.w / 2, y: r.y + r.h / 2 };
    const id = G.navMove(cards, missionState.lit!, dir, at);
    const n = id ? cards.get(id) : null;
    if (!id || !n) return;
    const v = dir === "up" || dir === "down";
    line = { id, x: v ? at.x : n.x + n.w / 2, y: v ? n.y + n.h / 2 : at.y };
    light(id);
  }

  /** Runs a board command. `false`: the board has no such command. */
  function run(cmd: G.BoardCommand | null): boolean {
    if (!cmd) return false;
    // The Recorder takes the moves, the acts and the time keys while it shows.
    if (hooks.recorder(cmd)) return true;
    switch (cmd) {
      case "up":
      case "down":
      case "left":
      case "right": move(cmd); break;
      case "go":
      case "go-alt": go(); break;
      case "view": hooks.toggleView(); break;
      case "page-back":
      case "page-fwd":
      case "end": return false;
      case "go-max": go(true); break;
      case "fit": fit(); break;
      case "zoom-in": zoomBy(1.2); break;
      case "zoom-out": zoomBy(1 / 1.2); break;
      case "close": closeMission(); break;
      // Esc: the search clears, and the keys go back to the board's lit card, lane or bracket.
      case "clear-search":
        search.value = "";
        draw();
        root.focus();
        break;
      case "search": toggleSearch(); break;
      case "next-waiting": light(nextWaitingCard()); break;
      case "panel": togglePanel(); break;
      case "menu": openMenu(); break;
      case "settings":
        closeMission();
        void settings.open();
        break;
      // Settings › Usage, as the top bar cell opens it.
      case "usage":
        closeMission();
        void settings.open("usage");
        break;
      case "skipper": {
        const s = skiffAgentSession();
        if (s) goToSession(s.id);
        else {
          closeMission();
          openSkiffAgent();
        }
        break;
      }
    }
    return true;
  }

  /** The action keys with a meaning on the open board. The menu bar sends its accelerators here through `runAction()`. */
  const BOARD_ACTIONS = new Set<Action>(["session-next", "session-prev", "list-project", "list-back", "next-waiting", "ledger", "project-menu"]);

  /** An action key on the open board: the moves, the next waiting card, the panel and the menu. */
  function missionKey(a: Action | null): boolean {
    if (!a || !missionOpen() || !BOARD_ACTIONS.has(a)) return false;
    return run(G.boardCommand("", a, false, false, { ctrl: false, shift: false, alt: false, meta: false }));
  }

  /** Ctrl+Shift+1..9 here: the Skipper card with that number, as a click on it. */
  function pickSkipper(n: number) {
    const id = missionState.numbered[n - 1];
    if (!id || !missionState.placed.cards.has(id)) return;
    light(id, false);
    go();
  }

  /** Ctrl+Shift+P here: into the search, or back out to the board. The search stays. */
  function toggleSearch() {
    if (document.activeElement === search) root.focus();
    else {
      search.focus();
      search.select();
    }
  }

  search.addEventListener("input", () => draw());

  /** A field that takes text: the search, or another input on the board. */
  const typing = (el: EventTarget | null) => el instanceof HTMLElement && (el.isContentEditable || el instanceof HTMLTextAreaElement || (el instanceof HTMLInputElement && !["button", "checkbox", "radio", "range"].includes(el.type)));

  /** Type to search: the character goes at the end of the search, which takes the keys, and the board filters at once. */
  function typeIntoSearch(ch: string) {
    search.focus();
    const end = search.value.length;
    search.setRangeText(ch, end, end, "end");
    draw();
  }

  /** The board's keys, on the board and in its search. */
  function onKey(e: KeyboardEvent) {
    const a = actionFor(e);
    if (a === "quit") return;
    const mods = { ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey, meta: e.metaKey };
    const cmd = G.boardCommand(e.key, a, e.target === search, !!search.value, mods);
    if (run(cmd)) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (cmd || e.isComposing || typing(e.target) || !G.typesIntoSearch(e.key, mods)) return;
    e.preventDefault();
    e.stopPropagation();
    typeIntoSearch(e.key);
  }
  root.addEventListener("keydown", onKey);
  find.addEventListener("keydown", onKey);

  // A press on the timeline can leave focus on the body. Let menus and
  // dialogs handle Escape first, then give an unhandled Escape to the board.
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.defaultPrevented && missionOpen()) onKey(e);
  });

  return { missionKey, pickSkipper, toggleSearch };
}
