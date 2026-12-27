import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

class El {
  children: El[] = [];
  parent: El | null = null;
  style: Record<string, string> = {};
  disabled = false;
  innerHTML = "";
  textContent: string;
  listeners: Record<string, (() => void)[]> = {};
  tag: string;
  className: string;
  constructor(tag: string, className = "", text = "") {
    this.tag = tag;
    this.className = className;
    this.textContent = text;
  }
  append(...nodes: El[]) {
    for (const n of nodes) {
      n.parent = this;
      this.children.push(n);
    }
  }
  insertBefore(node: El, ref: El | null) {
    if (node.parent) node.remove();
    node.parent = this;
    const i = ref ? this.children.indexOf(ref) : -1;
    if (i < 0) this.children.push(node);
    else this.children.splice(i, 0, node);
  }
  replaceChildren(...nodes: El[]) {
    for (const c of this.children) c.parent = null;
    this.children = [];
    this.append(...nodes);
  }
  remove() {
    if (!this.parent) return;
    this.parent.children = this.parent.children.filter((x) => x !== this);
    this.parent = null;
  }
  setAttribute() {}
  focus() {}
  contains(node: El | null): boolean { return node === this || this.children.some((c) => c.contains(node)); }
  getBoundingClientRect() { return { bottom: 48, right: 500 }; }
  addEventListener(k: string, f: () => void) { (this.listeners[k] ??= []).push(f); }
  all(): El[] { return [this, ...this.children.flatMap((c) => c.all())]; }
  querySelector(sel: string) {
    if (sel === "button:not(:disabled)") return this.all().find((e) => e.tag === "button" && !e.disabled) ?? null;
    return this.all().find((e) => e.className.split(" ").includes(sel.slice(1))) ?? null;
  }
}

test("hosts panel timer updates countdown in place without replacing buttons or rows", () => {
  const body = new El("body");
  const anchor = new El("button");
  let now = 10_000;
  let onTick: (() => void) | null = null;
  const hostListeners: (() => void)[] = [];
  const retried: string[] = [];
  const disconnected: string[] = [];
  const conns = [
    { entry: 0, endpoint: null, phase: "up" as const, lines: [] as string[], since: 0, next: 0 },
    { entry: 1, endpoint: "think", phase: "failed" as const, lines: ["Cannot reach skiffd"], since: 0, next: 32_000 },
  ];
  const mod = moduleFromSource(
    "../src/app/hostsPanel.ts",
    {
      "../ui/dom": {
        h: (t: string, c?: string, x?: string) => new El(t, c, x),
        button: (c: string, x: string, f: () => void) => {
          const b = new El("button", c, x);
          b.addEventListener("click", f);
          return b;
        },
      },
      "../platform/clipboard": { copyText: async () => {} },
      "../ui/alerts": { showError: () => {} },
      "./connections": {
        canDisconnect: (c: (typeof conns)[number]) => c.endpoint !== null,
        connectEndpoint: async () => {},
        disconnect: async (c: (typeof conns)[number]) => void disconnected.push(String(c.endpoint)),
        orderedConnections: () => conns,
        retry: (c: (typeof conns)[number]) => retried.push(String(c.endpoint)),
      },
      "./hosts": {
        hostLabel: (id: string | null) => (id === null ? "This computer" : "think-deb.local"),
        knownHosts: () => [{ id: "think", name: "think-deb.local" }],
      },
    },
    {
      Date: { now: () => now },
      innerWidth: 1000,
      window: {
        setInterval: (fn: () => void) => ((onTick = fn), 1),
        addEventListener: (_: string, fn: () => void) => hostListeners.push(fn),
        removeEventListener: () => {},
      },
      clearInterval() {},
      document: {
        body,
        addEventListener() {},
        removeEventListener() {},
      },
    },
    "",
  );

  mod.openHostsPanel(anchor, () => {});
  const panel = body.children[0]!;
  const timeEl = panel.querySelector(".hp-time")!;
  const tryAgain = panel.all().find((e) => e.textContent === "Try again")!;
  const cancelBtn = panel.all().find((e) => e.textContent === "Cancel")!;
  const footBtn = panel.all().find((e) => e.className === "hp-foot")!;
  assert.equal(timeEl.textContent, "Next try in 22 s");

  now += 1000;
  onTick!();
  assert.equal(timeEl.textContent, "Next try in 21 s");
  assert.strictEqual(panel.querySelector(".hp-time"), timeEl, "timer node stays mounted");
  assert.strictEqual(panel.all().find((e) => e.textContent === "Try again"), tryAgain, "Try again button is not replaced");
  assert.strictEqual(panel.all().find((e) => e.textContent === "Cancel"), cancelBtn, "Cancel button is not replaced");
  assert.strictEqual(panel.all().find((e) => e.className === "hp-foot"), footBtn, "footer button is not replaced");

  // New connecting output updates lines without replacing the Cancel button.
  (conns[1] as { phase: string; since: number; lines: string[] }).phase = "connecting";
  conns[1].since = now;
  conns[1].lines = ["0.1 s  Connecting"];
  for (const fn of hostListeners) fn();
  const cancelWhileConnecting = panel.all().find((e) => e.textContent === "Cancel")!;
  assert.strictEqual(cancelWhileConnecting, cancelBtn, "row action button survives phase change");
  conns[1].lines.push("0.5 s  Authenticated");
  for (const fn of hostListeners) fn();
  assert.strictEqual(panel.all().find((e) => e.textContent === "Cancel"), cancelBtn, "Cancel button survives new lines");

  const press = (kind: string) => cancelBtn.listeners[kind]!.forEach((fn) => fn());
  const row = cancelBtn.parent!;
  press("click");
  assert.deepEqual(disconnected, ["think"], "Cancel stops a host that still connects");
  disconnected.length = 0;

  // The host is up, but its refresh is slow: no panel event comes yet.
  (conns[1] as { phase: string }).phase = "up";
  assert.equal(cancelBtn.textContent, "Cancel");
  press("pointerdown");
  press("click");
  assert.deepEqual(disconnected, [], "a stale Cancel does not disconnect a connected host");
  assert.equal(cancelBtn.textContent, "Disconnect", "the stale click brings the row up to date");

  // The same change found by the timer, between the press and the release of Cancel.
  (conns[1] as { phase: string }).phase = "connecting";
  for (const fn of hostListeners) fn();
  press("pointerdown");
  (conns[1] as { phase: string }).phase = "up";
  onTick!();
  assert.equal(cancelBtn.textContent, "Disconnect");
  assert.equal(panel.querySelector(".hp-time"), null, "the timer goes when the host is up");
  assert.strictEqual(cancelBtn.parent, row, "the row and its button stay mounted");
  assert.strictEqual(panel.all().find((e) => e.className === "hp-foot"), footBtn);
  press("click");
  assert.deepEqual(disconnected, [], "a press that started on Cancel does not disconnect");
  press("pointerdown");
  press("click");
  assert.deepEqual(disconnected, ["think"], "Disconnect works on the next press");
});
