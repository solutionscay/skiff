import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

// A small DOM with capture and bubble, enough for the real pressClick.ts.
type Run = (ev: any) => void;
class El {
  tag: string;
  dataset: Record<string, string> = {};
  parent: El | null = null;
  kids: El[] = [];
  capture = new Map<string, Run[]>();
  bubble = new Map<string, Run[]>();
  constructor(tag: string, root = false) {
    this.tag = tag;
    if (root) this.connected = true;
  }
  connected = false;
  get isConnected(): boolean {
    return this.connected || !!this.parent?.isConnected;
  }
  append(...kids: El[]) {
    for (const k of kids) {
      k.parent = this;
      this.kids.push(k);
    }
  }
  replaceChildren(...kids: El[]) {
    for (const k of this.kids) k.parent = null;
    this.kids = [];
    this.append(...kids);
  }
  addEventListener(type: string, run: Run, useCapture = false) {
    const map = useCapture ? this.capture : this.bubble;
    map.set(type, [...(map.get(type) ?? []), run]);
  }
  closest(sel: string): El | null {
    for (let e: El | null = this; e; e = e.parent) if (e.tag === sel) return e;
    return null;
  }
  contains(n: El): boolean {
    for (let e: El | null = n; e; e = e.parent) if (e === this) return true;
    return false;
  }
  click() {
    dispatch(this, "click", { isTrusted: false });
  }
}

function dispatch(target: El, type: string, init: Record<string, unknown> = {}) {
  let stopped = false;
  const ev = { type, target, button: 0, clientX: 10, clientY: 10, isTrusted: true, ...init, stopPropagation: () => (stopped = true) };
  const path: El[] = [];
  for (let e: El | null = target; e; e = e.parent) path.unshift(e);
  for (const e of path) {
    for (const run of e.capture.get(type) ?? []) run(ev);
    if (stopped) return;
  }
  for (const e of path.reverse()) {
    for (const run of e.bubble.get(type) ?? []) run(ev);
    if (stopped) return;
  }
}

const { keepPressedClick } = moduleFromSource("../src/workspace/pressClick.ts", {}, {}, "");

/**
 * The Mac-Mini tree in the side panel: the Admiral's row opens its pane. A
 * press on it switches to Mac-Mini, and the switch draws the row again (its
 * watcher state now reads Mac-Mini's daemon), all before the release.
 */
function macMini() {
  const body = new El("body", true);
  const tree = new El("div");
  body.append(tree);
  const opened: string[] = [];
  let host = "this computer";
  const admiral = () => {
    const row = new El("button");
    row.dataset.session = "admiral";
    row.append(new El("span"));
    row.addEventListener("click", () => opened.push(`admiral on ${host}`));
    return row;
  };
  const draw = () => tree.replaceChildren(admiral());
  draw();
  // sidebar.ts: a press on the tree switches the Host, then a frame draws it.
  for (const type of ["pointerdown", "click"]) {
    tree.addEventListener(type, () => {
      if (host === "Mac-Mini") return;
      host = "Mac-Mini";
      draw();
    }, true);
  }
  keepPressedClick(tree);
  return { tree, opened, row: () => tree.kids[0] };
}

test("one click on a remote Admiral opens its pane, though the Host switch draws the row again during the press", () => {
  const m = macMini();
  const pressed = m.row().kids[0];
  dispatch(pressed, "pointerdown");
  assert.notEqual(m.row(), pressed.parent, "the switch drew a new row");
  dispatch(m.row().kids[0], "pointerup");
  // The browser sends the click to what both rows share: the tree.
  dispatch(m.tree, "click");
  assert.deepEqual(m.opened, ["admiral on Mac-Mini"]);
});

test("a click the browser still sends to the new row opens the pane once", () => {
  const m = macMini();
  dispatch(m.row().kids[0], "pointerdown");
  dispatch(m.row(), "pointerup");
  dispatch(m.row(), "click");
  assert.deepEqual(m.opened, ["admiral on Mac-Mini"]);
});

test("a press that moves off as a drag does not click", () => {
  const m = macMini();
  dispatch(m.row(), "pointerdown");
  dispatch(m.row(), "pointerup", { clientX: 40 });
  dispatch(m.tree, "click");
  assert.deepEqual(m.opened, []);
});

test("a row that stays during the press gets the one native click", () => {
  const m = macMini();
  dispatch(m.row(), "pointerdown");
  dispatch(m.row(), "pointerdown");
  dispatch(m.row(), "pointerup");
  dispatch(m.row(), "click");
  assert.deepEqual(m.opened, ["admiral on Mac-Mini"]);
});
