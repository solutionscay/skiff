/**
 * Drag a row of the Skippers list, with the gesture of rowDrag.ts: a fleet or
 * project Skipper in its Host's list, or any row of the Pinned section. Over a
 * row, the top half drops the drag before it and the bottom half after it. The
 * Skiff agent's row stays first in a Host's list: over it, the drag lands right
 * under it. Below the last row, the drag lands last. A row lands only in its own list.
 */
import { render } from "../app/renderRequest";
import { hostCan } from "../app/hostCaps";
import { h } from "../ui/dom";
import { rowDrag } from "./rowDrag";
import { movePin } from "./skipperPins";
import { moveSkipper } from "./skipperOrder";

const MARKS = ["drop-before", "drop-after"];

type Side = "before" | "after";
type Drop = { anchor: string; side: Side; el: HTMLElement; mark: string };

export function dragSkipper(down: MouseEvent, source: HTMLElement, scope: string, name: string) {
  if (!hostCan("skipper_config")) return;
  dragRow(down, source, name, (r) => r.dataset.scope, (anchor, side) => void moveSkipper(scope, anchor, side));
}

/** Drags a pinned row. It changes the order of the pins on this computer, and no Host's order. */
export function dragPin(down: MouseEvent, source: HTMLElement, key: string, name: string) {
  dragRow(down, source, name, (r) => r.dataset.pin, (anchor, side) => movePin(key, anchor, side));
}

/** `idOf`: what a movable row stands for. A row with none stays first. `move`: stores the drop of the row next to `anchor`. */
function dragRow(down: MouseEvent, source: HTMLElement, name: string, idOf: (r: HTMLElement) => string | undefined, move: (anchor: string, side: Side) => void) {
  if (down.button !== 0) return;
  const list = source.parentElement!;
  const rows = () => [...list.querySelectorAll<HTMLElement>(".sk-row")];
  const movable = () => rows().filter(idOf);
  if (movable().length < 2) return;

  function dropAt(x: number, y: number): Drop | null {
    const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("#sidebar-scroll .sk-row");
    if (!el) {
      // The empty part of the list, below the last row.
      const last = movable().pop()!;
      const box = list.getBoundingClientRect();
      if (last === source || x < box.left || x > box.right || y < last.getBoundingClientRect().bottom || y > box.bottom) return null;
      return { anchor: idOf(last)!, side: "after", el: last, mark: "drop-after" };
    }
    if (!list.contains(el) || el === source) return null;
    const anchor = idOf(el);
    if (!anchor) {
      const first = movable()[0];
      if (first === source) return null;
      return { anchor: idOf(first)!, side: "before", el, mark: "drop-after" };
    }
    const box = el.getBoundingClientRect();
    const side = y < box.top + box.height / 2 ? "before" : "after";
    return { anchor, side, el, mark: `drop-${side}` };
  }

  rowDrag<Drop>(down, source, {
    ghost() {
      const ghost = h("div", "tree-ghost");
      ghost.append(h("span", "tree-ghost-name", name));
      return ghost;
    },
    dropAt,
    mark(drop) {
      for (const el of list.querySelectorAll(".drop-before, .drop-after")) el.classList.remove(...MARKS);
      if (drop) drop.el.classList.add(drop.mark);
    },
    release(drop, dragged) {
      if (drop) {
        // A drop next to the row's own place changes nothing, so nothing is stored.
        const order = movable();
        const at = order.indexOf(source);
        const to = order.findIndex((r) => idOf(r) === drop.anchor) + (drop.side === "after" ? 1 : 0);
        if (to !== at && to !== at + 1) return move(drop.anchor, drop.side);
      }
      if (dragged) render("skippers-order");
    },
    cancel: () => render("skippers-order"),
  });
}
