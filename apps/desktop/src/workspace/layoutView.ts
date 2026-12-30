import type { Layout, SplitDir } from "../platform/types";
import { clampRatio, shape } from "./layout";



// ---------- view ----------

interface Cell { cell: HTMLDivElement; head: HTMLDivElement; body: HTMLDivElement }

interface ViewOpts {
  /** Move the session's terminal into `body`. */
  attach: (session: string, body: HTMLElement) => void;
  /** Fill a pane header. Runs on every sync. */
  head: (session: string, head: HTMLElement, cell: HTMLElement) => void;
  focus: (session: string) => void;
  menu: (session: string, e: MouseEvent) => void;
  /** Pane sizes changed: fit the terminals. */
  resized: () => void;
  /** A divider drag ended. The layout passed to sync holds the new ratio. */
  committed: () => void;
  /**
   * A dock that stands on the near side of one pane, between it and its split
   * partner. Its width is `--dock-w` on the layout root. The row splits around
   * it share what is left by their ratios. Runs on every sync.
   */
  dock?: () => { session: string; el: HTMLElement } | null;
}

function nodeAt(l: Layout, path: string): Layout {
  for (const k of path) if (l.type === "split") l = k === "a" ? l.a : l.b;
  return l;
}

/**
 * Renders a layout tree into `host` as nested flex boxes with dividers that take no room.
 * Rebuilds the DOM only when the tree shape changes.
 */
export function createLayoutView(host: HTMLElement, o: ViewOpts) {
  const root = document.createElement("div");
  root.className = "layout";
  host.appendChild(root);

  let current: Layout | null = null;
  let key = "";
  let cells = new Map<string, Cell>();
  /** First-side element of each split, by path from the root. */
  let firsts = new Map<string, HTMLElement>();
  /** The dock of the last sync, and the split paths whose a or b side holds it. */
  let dock: { session: string; el: HTMLElement } | null = null;
  let dockSide = new Map<string, "a" | "b">();
  // A pane can change size while the terminal area's outer size stays fixed.
  const resize = new ResizeObserver(() => o.resized());

  // DOM text and the WebGL canvas round fractional pane origins differently.
  // Let the second child take the remaining pixel on odd-sized splits.
  const snap = typeof CSS !== "undefined" && CSS.supports?.("flex", "0 0 round(nearest, 50%, 1px)");
  function basis(r: number, side?: "a" | "b"): string {
    // A row split around the dock: the sides share the width without it, and the side with the dock adds it.
    const size = side
      ? `calc((100% - var(--dock-w, 0px)) * ${r.toFixed(5)}${side === "a" ? " + var(--dock-w, 0px)" : ""})`
      : `${(r * 100).toFixed(3)}%`;
    return snap ? `0 0 round(nearest, ${size}, 1px)` : `0 0 ${size}`;
  }

  const holds = (l: Layout, id: string): boolean => (l.type === "pane" ? l.session === id : holds(l.a, id) || holds(l.b, id));
  function sideOf(l: Layout): "a" | "b" | undefined {
    if (!dock || l.type !== "split" || l.dir !== "row") return undefined;
    return holds(l.a, dock.session) ? "a" : holds(l.b, dock.session) ? "b" : undefined;
  }

  function node(l: Layout, path: string): HTMLElement {
    if (l.type === "pane") {
      const cell = document.createElement("div");
      cell.className = "cell";
      cell.dataset.session = l.session;
      const head = document.createElement("div");
      head.className = "cell-head";
      const body = document.createElement("div");
      body.className = "cell-body";
      cell.append(head, body);
      resize.observe(body);
      const id = l.session;
      // Head buttons act on click; a focus render on mousedown would replace them first.
      cell.addEventListener("mousedown", (e) => {
        if (!(e.target as Element).closest("button")) o.focus(id);
      }, true);
      cell.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        o.menu(id, e);
      });
      cells.set(id, { cell, head, body });
      if (dock?.session !== id) return cell;
      // The dock stands on the side of the pane that faces its partner.
      const wrap = document.createElement("div");
      wrap.className = "dock-wrap";
      wrap.append(...(path.endsWith("a") ? [cell, dock.el] : [dock.el, cell]));
      return wrap;
    }
    const box = document.createElement("div");
    box.className = `split ${l.dir}`;
    const a = node(l.a, path + "a");
    const b = node(l.b, path + "b");
    const side = sideOf(l);
    if (side) dockSide.set(path, side);
    a.style.flex = basis(l.ratio, side);
    b.style.flex = "1 1 0";
    firsts.set(path, a);
    const div = document.createElement("div");
    div.className = "divider";
    div.addEventListener("mousedown", (e) => drag(e, box, a, path, l.dir));
    box.append(a, div, b);
    return box;
  }

  function drag(e: MouseEvent, box: HTMLElement, a: HTMLElement, path: string, dir: SplitDir) {
    if (e.button !== 0) return;
    e.preventDefault();
    const r = box.getBoundingClientRect();
    // Around the dock, the ratio counts the width without it.
    const side = dir === "row" ? dockSide.get(path) : undefined;
    const d = side && dock ? dock.el.getBoundingClientRect().width : 0;
    document.body.classList.add(dir === "row" ? "dragging-col" : "dragging-row");
    let frame = 0;
    const move = (m: MouseEvent) => {
      const n = current && nodeAt(current, path);
      if (!n || n.type !== "split") return;
      n.ratio = clampRatio(dir === "row" ? (m.clientX - r.left - (side === "a" ? d : 0)) / Math.max(1, r.width - d) : (m.clientY - r.top) / r.height);
      a.style.flex = basis(n.ratio, side);
      if (!frame) frame = requestAnimationFrame(() => {
        frame = 0;
        o.resized();
      });
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      document.body.classList.remove("dragging-col", "dragging-row");
      o.resized();
      o.committed();
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  }

  /** Returns true when any divider moved. */
  function applyRatios(l: Layout, path: string): boolean {
    if (l.type !== "split") return false;
    let changed = false;
    const a = firsts.get(path);
    if (a) {
      const flex = a.style.flex;
      a.style.flex = basis(l.ratio, dockSide.get(path));
      changed = a.style.flex !== flex;
    }
    const ca = applyRatios(l.a, path + "a");
    const cb = applyRatios(l.b, path + "b");
    return changed || ca || cb;
  }

  /** Shows `layout`. "rebuilt" when panes moved, "resized" when only dividers moved. */
  function sync(layout: Layout | null): "rebuilt" | "resized" | false {
    current = layout;
    const d = o.dock?.() ?? null;
    dock = d && layout && holds(layout, d.session) ? d : null;
    const next = `${shape(layout)}|${dock?.session ?? ""}`;
    let rebuilt: "rebuilt" | "resized" | false = false;
    if (next !== key) {
      key = next;
      resize.disconnect();
      cells = new Map();
      firsts = new Map();
      dockSide = new Map();
      // A dock that moves keeps its keys and its scroll.
      const el = d?.el;
      const keys = !!el?.contains(document.activeElement);
      const scroll = el ? [...el.querySelectorAll<HTMLElement>("[data-scroll]")].map((x) => x.scrollTop) : [];
      root.replaceChildren(...(layout ? [node(layout, "")] : []));
      if (el?.isConnected) {
        el.querySelectorAll<HTMLElement>("[data-scroll]").forEach((x, i) => (x.scrollTop = scroll[i] ?? 0));
        if (keys) el.focus({ preventScroll: true });
      }
      for (const [id, c] of cells) o.attach(id, c.body);
      rebuilt = "rebuilt";
    } else if (layout && applyRatios(layout, "")) {
      rebuilt = "resized";
    }
    for (const [id, c] of cells) o.head(id, c.head, c.cell);
    return rebuilt;
  }

  function cellRects(): Map<string, DOMRect> {
    return new Map([...cells].map(([id, c]) => [id, c.cell.getBoundingClientRect()]));
  }

  return { sync, cellRects, body: (id: string) => cells.get(id)?.body ?? null };
}
