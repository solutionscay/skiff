import { test } from "node:test";
import assert from "node:assert/strict";
import { flush, moduleFromSource } from "./workspaceHarness.ts";

/** Review M6 P2: the real peek module's ledger result viewer across a new
 *  data connection. A result keeps its own uid and title, is read again from
 *  the new connection, and is never replaced by the row's own preview. */

class El {
  cls: string;
  text: string;
  kids: El[] = [];
  parent: El | null = null;
  hidden = false;
  tabIndex = 0;
  constructor(_tag: string, cls = "", text = "") {
    this.cls = cls;
    this.text = text;
  }
  get classList() {
    return { contains: (c: string) => this.cls.split(" ").includes(c), add() {} };
  }
  append(...kids: (El | string)[]) {
    for (const k of kids) {
      if (typeof k === "string") this.text += k;
      else {
        k.parent = this;
        this.kids.push(k);
      }
    }
  }
  appendChild(k: El) {
    this.append(k);
    return k;
  }
  setAttribute() {}
  addEventListener() {}
  focus() {}
  contains(n: unknown): boolean {
    for (let x = n as El | null; x; x = x.parent) if (x === this) return true;
    return false;
  }
  remove() {
    if (this.parent) this.parent.kids = this.parent.kids.filter((k) => k !== this);
    this.parent = null;
  }
  querySelector(sel: string): El | null {
    const want = sel.split(",").map((s) => s.trim().split(".").pop()!);
    for (const k of this.kids) {
      if (want.some((c) => k.classList.contains(c))) return k;
      const r = k.querySelector(sel);
      if (r) return r;
    }
    return null;
  }
  replaceWith(n: El) {
    const p = this.parent!;
    p.kids[p.kids.indexOf(this)] = n;
    n.parent = p;
    this.parent = null;
  }
  get all(): string {
    return [this.text, ...this.kids.map((k) => k.all)].join(" ");
  }
}

function viewer(coverPanes = (_covered: boolean) => {}, stubs: Record<string, unknown> = {}, globals: Record<string, unknown> = {}) {
  const main = new El("main");
  const document = { activeElement: null as unknown, addEventListener() {} };
  const h = (tag: string, cls = "", text = "") => new El(tag, cls, text);
  const reads: { cmd: string; args: any; settle: { ok: (v: unknown) => void; fail: (e: unknown) => void } }[] = [];
  let epoch = 1;
  // The current sidebar row: the coordinator's (no preview), or a Host file's.
  const rows: Record<string, unknown> = {
    coordinator: undefined,
    file: { kind: "host-file", path: "web/notes.md", wt: "/srv/web", file: "notes.md", copy: false },
  };
  let row = "coordinator";
  const mod = moduleFromSource(
    "../src/terminal/peek.ts",
    {
      "@tauri-apps/api/core": { invoke: () => Promise.resolve(null), Channel: class {} },
      "../ui/dom": { $: () => main, h, button: (cls: string, text: string) => h("button", cls, text) },
      "../ui/icons": { icon: () => h("svg") },
      "../ui/alerts": { showError() {} },
      "../app/keyboard": { currentRow: () => ({ key: row }), itemKey: (r: { key: string }) => r.key, appKey: () => null },
      "../app/renderRequest": { render() {} },
      "../app/state": { S: {}, sessions: new Map() },
      "../workspace/rowActs": { rowActs: (key: string) => ({ preview: rows[key] }) },
      "./terminalState": { panes: new Map() },
      "./terminal": { fitShown() {} },
      "./terminalRuntime": { coverPanes },
      "../app/hostCaps": {
        hostInvoke: (_cap: string, cmd: string, args: unknown) =>
          new Promise((ok, fail) => reads.push({ cmd, args: JSON.parse(JSON.stringify(args)), settle: { ok, fail } })),
      },
      "../app/dataPlane": { dataEpoch: () => epoch },
      "../app/hosts": { hostName: () => "devbox", isRemote: () => true },
      "./diffView": { diffState: (text: string) => h("div", "diff-view-body", text) },
      "./fileView": { fileBody: (f: { text: string }) => h("div", "diff-view-body", f.text) },
      ...stubs,
    },
    { Promise, Map, Set, JSON, document, window: { setTimeout: () => 0 }, clearTimeout() {}, URL, ...globals },
    "",
  );
  const text = (f: string) => ({ content: "text", text: f, truncated: false });
  return {
    mod, reads,
    card: () => main.kids.at(-1)?.all ?? "",
    newConnection: () => void epoch++,
    on: (key: string) => void (row = key),
    text,
  };
}

test("review M6 P2: a shown ledger result is read again on a new data connection, by its own uid", async () => {
  for (const over of ["coordinator", "file"]) {
    const v = viewer();
    v.on(over);
    if (over === "file") {
      // The file row's own preview shows first; the result opens over it.
      v.mod.startPreview("file", false);
      v.reads.shift()!.settle.ok(v.text("file body"));
      await flush();
    }
    v.mod.openLedgerResult("a1b2c3d4", "Write the notes");
    assert.deepEqual(v.reads.map((r) => [r.cmd, r.args]), [["ledger_result", { uid: "a1b2c3d4" }]]);
    v.reads.shift()!.settle.ok(v.text("old result"));
    await flush();
    assert.match(v.card(), /Result: Write the notes.*old result/s, over);
    // A new data connection: the dispatcher reads the result again, not the row's file.
    v.newConnection();
    v.mod.refreshHostDiff();
    assert.deepEqual(v.reads.map((r) => [r.cmd, r.args]), [["ledger_result", { uid: "a1b2c3d4" }]], over);
    v.reads.shift()!.settle.ok(v.text("new result"));
    await flush();
    assert.match(v.card(), /Result: Write the notes.*new result/s, over);
    assert.doesNotMatch(v.card(), /old result|file body/, over);
  }
});

test("review M6 P2: a pending ledger result from an older connection never shows; the new read does", async () => {
  const v = viewer();
  v.mod.openLedgerResult("a1b2c3d4", "Write the notes");
  const stale = v.reads.shift()!;
  v.newConnection();
  v.mod.refreshHostDiff();
  const fresh = v.reads.shift()!;
  assert.deepEqual(fresh.args, { uid: "a1b2c3d4" });
  stale.settle.ok(v.text("old result"));
  await flush();
  assert.doesNotMatch(v.card(), /old result/);
  fresh.settle.ok(v.text("new result"));
  await flush();
  assert.match(v.card(), /new result/);
  // Nothing else was asked: no path, no opener.
  assert.equal(v.reads.length, 0);
});

test("a row's own preview after a result is read again as the row's, not as the result", async () => {
  const v = viewer();
  v.on("coordinator");
  v.mod.openLedgerResult("a1b2c3d4", "Write the notes");
  v.reads.shift()!.settle.ok(v.text("result"));
  await flush();
  v.on("file");
  v.mod.startPreview("file", false);
  v.reads.shift()!.settle.ok(v.text("file body"));
  await flush();
  v.newConnection();
  v.mod.refreshHostDiff();
  assert.deepEqual(v.reads.map((r) => r.cmd), ["read_file"]);
});

test("the latency trace's echo message does not reach a peek's terminal", async () => {
  let channel: { onmessage(m: unknown): void };
  const wrote: string[] = [];
  const term = { attachCustomKeyEventHandler() {}, onData() {}, write: (b: Uint8Array) => void wrote.push(new TextDecoder().decode(b)) };
  const v = viewer(undefined, {
    "@tauri-apps/api/core": { invoke: () => Promise.resolve(null), Channel: class { constructor() { channel = this as never; } } },
    "../platform/ipcBytes": moduleFromSource("../src/platform/ipcBytes.ts", {}, { TextEncoder }, ""),
    "../diagnostics/latency": moduleFromSource("../src/diagnostics/latency.ts", {}, {}, ""),
    "./peekTerminal": { newPeek: () => ({ term, fit: { fit() {} } }) },
    "../app/hostCaps": { hostInvoke: async () => ({ id: "peek", peek: true }) },
  });
  v.mod.peekText("micro SKIPPER.md", "/srv", "/srv/SKIPPER.md", () => {});
  await flush();
  channel!.onmessage({ wrote: 1, read: 2 });
  channel!.onmessage([104, 105]);
  assert.deepEqual(wrote, ["hi"]);
});

test("a peek session is cleaned up by its own app, or by any app once its owner has gone", async () => {
  const killed = (v: ReturnType<typeof viewer>) => v.reads.filter((r) => r.cmd === "kill_session").map((r) => r.args.session);
  const running = { interactive: true, state: "idle" };
  const v = viewer();
  v.mod.strayPeek({ id: "theirs", peek_owner: "other", ...running }, "me");
  v.mod.strayPeek({ id: "theirs-done", peek_owner: "other", interactive: true, state: "done" }, "me");
  assert.deepEqual(killed(v), []);
  // Another app's command, before it took the terminal: this app must not hold it as its own app.
  v.mod.strayPeek({ id: "starting", peek_owner: "other", interactive: false, state: "idle" }, "me");
  v.mod.peekUpdated({ id: "starting", peek_owner: "other", interactive: true });
  assert.deepEqual(killed(v), []);
  v.mod.strayPeek({ id: "mine", peek_owner: "me", ...running }, "me");
  v.mod.strayPeek({ id: "left", ...running }, "me");
  assert.deepEqual(killed(v), ["mine", "left"]);
});

test("a page reload keeps its terminal tool until its owner has gone", async () => {
  const store = { getItem: () => JSON.stringify({ tool: JSON.stringify(["file", "a.md", "/srv", "micro a.md", "/srv"]) }), setItem() {} };
  const v = viewer(undefined, { "./peekTerminal": { newPeek: () => ({ term: { attachCustomKeyEventHandler() {}, onData() {} }, fit: { fit() {} } }), tookTerminal() {} } }, { sessionStorage: store });
  v.mod.strayPeek({ id: "tool", peek_owner: "me", interactive: true, state: "idle" }, "me");
  assert.deepEqual(v.reads, []);
  // Its owner has gone: another run of the app reads no such session as its own.
  v.mod.strayPeek({ id: "tool", peek_owner: null, interactive: true, state: "idle" }, "me");
  assert.deepEqual(v.reads.map((r) => [r.cmd, r.args.session]), [["kill_session", "tool"]]);
});

test("covered panes skip queued and direct draws through renderer changes and late preview replies", async () => {
  let reveals = 0;
  const runtime = moduleFromSource("../src/terminal/terminalRuntime.ts", {
    "../workspace/ledgerMotion": { coverLedgerMotion() {} },
    "../diagnostics/stalls": { viewOpened() {} },
    "./terminalGlass": { startFrame() {} },
    "../app/render": { render: () => reveals++ },
  }, {
    document: { body: { classList: { toggle() {} } }, fonts: { load: () => Promise.resolve([]) } },
    window: { addEventListener() {} },
    performance,
  }, "\nexports.gatePaneRendering = gatePaneRendering;");
  let draws = 0;
  let events = 0;
  const renderer = () => ({ renderRows(_start = 0, _end = 23) { draws++; } });
  const service = {
    _renderer: { value: renderer() },
    _renderRows(start: number, end: number) { this._renderer.value.renderRows(start, end); events++; },
    setRenderer(value: ReturnType<typeof renderer>) { this._renderer.value = value; },
  };
  runtime.gatePaneRendering({ _core: { _renderService: service }, modes: { synchronizedOutputMode: false } });
  const queued = () => service._renderRows(0, 23);
  const v = viewer(runtime.coverPanes);
  v.mod.openLedgerResult("old", "Old");
  const old = v.reads.shift()!;
  queued();
  service._renderer.value.renderRows();
  service.setRenderer(renderer());
  queued();
  service._renderer.value.renderRows();
  assert.equal(draws, 0);
  assert.equal(events, 0);
  v.mod.closePreview();
  v.mod.openLedgerResult("new", "New");
  old.settle.ok(v.text("stale"));
  await flush();
  queued();
  assert.equal(draws, 0);
  assert.doesNotMatch(v.card(), /stale/);
  runtime.coverPanes(true, "mission");
  runtime.coverPanes(true, "settings");
  v.mod.closePreview();
  v.reads.shift()!.settle.ok(v.text("late"));
  await flush();
  assert.equal(runtime.coverPanes(false, "mission"), false);
  assert.equal(reveals, 0);
  queued();
  assert.equal(draws, 0);
  assert.equal(runtime.coverPanes(false, "settings"), true);
  assert.equal(runtime.coverPanes(false, "settings"), false);
  assert.equal(reveals, 1);
  queued();
  assert.equal(draws, 1);
  assert.equal(events, 1);
  assert.equal(v.mod.previewOnScreen(), false);
});

test("a result on this computer opens as Open with says, never in the page's viewer; a remote Host's opens in the viewer", async () => {
  const calls: unknown[] = [];
  const errors: string[] = [];
  let reply: () => Promise<unknown> = () => Promise.resolve(null);
  const at = (remote: boolean) => viewer(undefined, {
    "@tauri-apps/api/core": { invoke: (cmd: string, args: unknown) => (cmd === "open_ledger_result" && calls.push(JSON.parse(JSON.stringify(args))), cmd === "open_ledger_result" ? reply() : Promise.resolve(null)), Channel: class {} },
    "../app/hosts": { hostName: () => "devbox", isRemote: () => remote },
    "../ui/alerts": { showError: (e: unknown) => errors.push(String(e)) },
    "./peekTerminal": { newPeek: () => ({ term: { attachCustomKeyEventHandler() {}, onData() {} }, fit: { fit() {} } }) },
  });
  const v = at(false);
  // An app took the file: nothing shows here.
  reply = () => Promise.resolve({ path: "/home/me/results/a.md", opened: { kind: "default" } });
  v.mod.openLedgerResult("a1b2c3d4", "Write the notes");
  await flush();
  assert.deepEqual(calls, [{ uid: "a1b2c3d4" }]);
  assert.equal(v.mod.previewOnScreen(), false);
  assert.deepEqual(v.reads, []);
  // The setting says Peek: its command starts in the peek.
  reply = () => Promise.resolve({ path: "/home/me/results/a.md", opened: { kind: "run", script: "micro a.md", cwd: "/home/me/results" } });
  v.mod.openLedgerResult("a1b2c3d4", "Write the notes");
  await flush();
  assert.equal(v.mod.previewOnScreen(), true);
  assert.deepEqual(v.reads.map((r) => r.cmd), ["create_session"]);
  assert.match(JSON.stringify(v.reads[0].args), /micro a\.md/);
  // A refused path is one error line, with no viewer.
  const w = at(false);
  reply = () => Promise.reject("row a1b2c3d4 has no result to open");
  w.mod.openLedgerResult("a1b2c3d4", "Write the notes");
  await flush();
  assert.deepEqual(errors, ["row a1b2c3d4 has no result to open"]);
  assert.equal(w.mod.previewOnScreen(), false);
  assert.deepEqual(w.reads, []);
  // Another Host: its own read, and no opener here.
  const r = at(true);
  r.mod.openLedgerResult("a1b2c3d4", "Write the notes");
  assert.deepEqual(r.reads.map((x) => x.cmd), ["ledger_result"]);
  assert.equal(calls.length, 3);
});

test("an app that prints and ends well never shows in the peek, at once or later; a printing tool and a failure do", async () => {
  const rule = moduleFromSource("../src/terminal/peekTerminal.ts", {}, {}, "");
  /** Opens a file with `script`, which prints and ends with `code`. `late`: it was let go as an app first. */
  const shows = async (script: string, code: number, late: boolean) => {
    let letGo = () => {};
    const el = { hidden: true, parentElement: null, classList: { add() {}, remove() {} }, remove() {}, contains: () => false };
    const term = {
      attachCustomKeyEventHandler() {}, onData() {}, write() {}, dispose() {}, focus() {},
      buffer: { active: { length: 1, getLine: () => ({ translateToString: () => "[INFO] a log line" }) } },
    };
    const v = viewer(undefined, {
      "@tauri-apps/api/core": {
        invoke: async (cmd: string, args: any) =>
          cmd === "open_file" ? { kind: "run", script, cwd: "/srv" } : cmd === "opens_window" ? args.script.startsWith("editor ") : null,
        Channel: class {},
      },
      "../app/hostCaps": { hostInvoke: async (_: string, cmd: string) => (cmd === "create_session" ? { id: "s", peek: true } : null) },
      "./peekCard": { peekRoot: () => ({ appendChild() {} }), slot: { el: null }, clearCard() {}, peekOverSettings() {}, cardAction: () => null, splitPath: () => ({ name: "a.md", dir: "/srv" }) },
      "./peekTerminal": { ...rule, newPeek: (o: any) => ({ ...o, el, term, fit: { fit() {} }, resize: { disconnect() {} }, shown: false, exited: false, interactive: false, got: true, lastOutput: 0, writing: 0 }) },
    }, { Date, window: { setTimeout: (f: () => void, ms: number) => (ms >= 3000 ? void (letGo = f) : setTimeout(f, ms)) } });
    v.mod.openPath("/srv/a.md");
    await flush();
    if (late) letGo();
    v.mod.peekExited("s", code);
    await new Promise((ok) => setTimeout(ok, 250));
    return v.mod.previewOnScreen() && !el.hidden;
  };
  for (const late of [false, true]) {
    assert.deepEqual(await Promise.all([shows("editor '/srv/a.md'", 0, late), shows("printer '/srv/a.md'", 0, late), shows("editor '/srv/a.md'", 3, late)]), [false, true, true], late ? "later" : "at once");
  }
});
