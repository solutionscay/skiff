import { test } from "node:test";
import assert from "node:assert/strict";
import { flush, moduleFromSource } from "./workspaceHarness.ts";

/** The real hosts module over a fake `invoke`, `listen` and document. */
type Host = { id: string; name: string; destination: string; user: string | null; port: number | null; socket: string | null; state: string };
type Answer = { selected: string | null; localName?: string; hosts: Host[]; clipboard: boolean };

/** `live`: what Rust's `host_clipboard` answers now, for the identity the
 *  window's live connection accepted and the file as it is now. */
function hosts(answer: Answer, live = { clipboard: answer.clipboard }) {
  const calls: [string, unknown][] = [];
  const listeners = new Map<string, (e: unknown) => void>();
  let reloads = 0;
  const invoke = async (command: string, args?: unknown) => {
    calls.push([command, args]);
    if (command === "list_hosts") return structuredClone(answer);
    if (command === "host_clipboard") return live.clipboard;
  };
  const document = { title: "", getElementById: () => null };
  const mod = moduleFromSource(
    "../src/app/hosts.ts",
    {
      "@tauri-apps/api/core": { invoke },
      "@tauri-apps/api/event": { listen: async (name: string, run: (e: unknown) => void) => void listeners.set(name, run) },
      "../ui/contextMenu": { ctxMenu: { open() {} } },
      "../ui/confirm": { confirmAction: async () => true },
      "./badge": { linkLost() {} },
      "../ui/dom": { h: () => ({}) },
      "../ui/alerts": { showError(e: unknown) { throw e; } },
    },
    { document, location: { reload: () => reloads++ }, Promise, Set, structuredClone },
    "\nexports.__pick = pick;",
  );
  return { mod, calls, listeners, document, reloads: () => reloads };
}

const devbox: Host = { id: "h_dev", name: "devbox", destination: "alice@devbox.lan", user: null, port: null, socket: "/run/user/1000/skiff/skiffd.sock", state: "ok" };

/** The real osc52 module over the given hosts module; returns the texts it
 *  put on the clipboard and a way to feed it an OSC 52 sequence. */
function osc52(hostsMod: unknown) {
  const copied: string[] = [];
  let handler!: (data: string) => boolean;
  const mod = moduleFromSource(
    "../src/terminal/osc52.ts",
    {
      "../platform/clipboard": { copyText: async (t: string) => void copied.push(t) },
      "../ui/alerts": { showError(e: unknown) { throw e; } },
      "../app/hosts": hostsMod,
      "../diagnostics/clipTrace": { traceCopy: () => undefined, traceOsc52Refused() {} },
    },
    { atob, TextDecoder, Uint8Array },
    "",
  );
  mod.handleOsc52({ parser: { registerOscHandler: (_: number, f: (d: string) => boolean) => void (handler = f) } });
  return { copied, send: (text: string) => handler(`c;${btoa(text)}`) };
}

test("this Mac writes the clipboard; a remote Host only after it is allowed", async () => {
  const local = hosts({ selected: null, localName: "workstation", hosts: [devbox], clipboard: false });
  await local.mod.loadHosts();
  assert.equal(local.mod.isRemote(), false);
  assert.equal(await local.mod.clipboardWrites(), true);
  assert.equal(local.mod.clipboardAllowed(), true);
  assert.equal(local.document.title, "Skiff Classic — This computer (workstation)");
  assert.equal(local.calls.filter(([c]) => c === "host_clipboard").length, 0);

  const remote = hosts({ selected: "h_dev", hosts: [devbox, { ...devbox, id: "h_other", name: "other", destination: "other" }], clipboard: false });
  await remote.mod.loadHosts();
  assert.equal(remote.mod.isRemote(), true);
  assert.equal(remote.mod.hostName(), "devbox");
  assert.equal(remote.document.title, "Skiff Classic — devbox");
  assert.equal(await remote.mod.clipboardWrites(), false);
  assert.equal(remote.mod.clipboardAllowed(), false);

  const allowed = hosts({ selected: "h_dev", hosts: [devbox], clipboard: true });
  await allowed.mod.loadHosts();
  assert.equal(await allowed.mod.clipboardWrites(), true);
  assert.equal(allowed.mod.clipboardAllowed(), true);
});

/** Residual P2: window 1 stays connected to B; window 2 accepts C at the
 *  same destination and allows C. Window 1's page reloads: Rust answers for
 *  its live B connection, so OSC 52 from B writes nothing, and only Rust's
 *  answer at the time of each write counts, never a value the page loaded. */
test("OSC 52 follows the live identity Rust checks on each write, not the loaded list", async () => {
  // Window 1 after the reload: live B has no permission.
  const w1 = hosts({ selected: "h_dev", hosts: [devbox], clipboard: false });
  await w1.mod.loadHosts();
  const t1 = osc52(w1.mod);
  t1.send("from B");
  await flush();
  assert.deepEqual(t1.copied, []);
  assert.equal(w1.calls.filter(([c]) => c === "host_clipboard").length, 1, "asked Rust for this write");

  // A page that loaded a permission it no longer has: another window
  // accepted another identity since. The write asks again and is refused.
  const live = { clipboard: true };
  const stale = hosts({ selected: "h_dev", hosts: [devbox], clipboard: true }, live);
  await stale.mod.loadHosts();
  const t2 = osc52(stale.mod);
  t2.send("allowed");
  await flush();
  assert.deepEqual(t2.copied, ["allowed"]);
  live.clipboard = false;
  t2.send("after another window accepted C");
  await flush();
  assert.deepEqual(t2.copied, ["allowed"]);
  assert.equal(stale.mod.clipboardAllowed(), true, "the menu keeps what the page loaded until it reloads");

  // A failed check allows nothing.
  const failing = moduleFromSource(
    "../src/app/hosts.ts",
    {
      "@tauri-apps/api/core": {
        invoke: async (c: string) => {
          if (c === "list_hosts") return { selected: "h_dev", hosts: [devbox], clipboard: true };
          throw Error("no answer");
        },
      },
      "@tauri-apps/api/event": { listen: async () => {} },
    },
    { document: { title: "", getElementById: () => null }, Promise },
    "",
  );
  await failing.loadHosts();
  const t3 = osc52(failing);
  t3.send("x");
  await flush();
  assert.deepEqual(t3.copied, []);
});

test("flat names qualify only cross-Host collisions and distinguish old duplicates", async () => {
  const { flatNames } = await import("../src/platform/hostNames.ts");
  const a = {entry:1,host:"dev",id:"aa11",name:"shell",path:"/work"};
  const b = {...a,id:"aa22"};
  const c = {...a,entry:2,host:"build"};
  const d = {...a,id:"aa33",name:"lint"};
  const e = {...d,id:"aa44",path:"/tools"};
  const unique = {...a,id:"aa55",name:"release"};
  const labels = flatNames([a,b,c,d,e,unique]);
  assert.deepEqual([a,b,c,d,e,unique].map(x => labels.get(x)),[
    "dev:shell · aa11","dev:shell · aa22","build:shell","lint · /work","lint · /tools","release",
  ]);
  assert.equal(flatNames([a]).get(a),"shell");
});

test("a lost link turns input off once and starts one recovery", async () => {
  const h = hosts({ selected: "h_dev", hosts: [devbox] });
  await h.mod.loadHosts();
  let reconnects = 0;
  let onlines = 0;
  let finish!: () => void;
  h.mod.watchHostLink(
    () => {
      reconnects++;
      return new Promise<void>((r) => (finish = r));
    },
    () => onlines++,
  );
  await flush();
  const lost = h.listeners.get("skiff:host-lost")!;
  lost({ payload: { entry: 1, endpoint: "h_dev", host: "fixture", generation: 1 } });
  assert.equal(h.mod.hostConnected(), false);
  assert.equal(reconnects, 1);
  finish();
  await flush();
  assert.equal(h.mod.hostConnected(), true);
  assert.equal(onlines, 1);
  lost({ payload: { entry: 1, endpoint: "h_dev", host: "fixture", generation: 1 } });
  assert.equal(reconnects, 2);
});

/** Review P2 (race.mjs): the real hosts and daemon modules. The new link
 *  drops while recovery subscribes to events, and that subscription fails.
 *  The loss is kept, the whole recovery runs again, and only the second,
 *  clean run turns input back on and shows the Host connected. */
test("a second loss during recovery runs the whole recovery again before input is on", async () => {
  let lost!: (e: unknown) => void;
  const immediate = (f: () => void) => setImmediate(f);
  const hostsMod = moduleFromSource(
    "../src/app/hosts.ts",
    {
      "@tauri-apps/api/core": { invoke: async () => ({ selected: "fixture", hosts: [] }) },
      "@tauri-apps/api/event": { listen: async (_: string, cb: (e: unknown) => void) => void (lost = cb) },
      "./badge": { linkLost() {} },
    },
    { document: { title: "", getElementById: () => null }, Promise, setTimeout: immediate, console: { error() {} } },
    "",
  );
  await hostsMod.loadHosts();
  const noop = () => {};
  const elem = { querySelector: () => ({}), replaceChildren: noop, set textContent(_: string) {}, set title(_: string) {} };
  let muted = false;
  const mutes: boolean[] = [];
  let attaches = 0;
  let subscribes = 0;
  const daemon = moduleFromSource(
    "../src/app/daemon.ts",
    {
      "./badge": { linkLost() {}, listRead() {} },
      "../workspace/status": { waitingNow: () => 0 },
      "./connectPanel": { connectAttempt() {}, connectDone() {}, connectFailed() {}, connectWait: async () => {} },
      "@tauri-apps/api/core": { invoke: async () => ({ connected: true }), Channel: class {} },
      "@tauri-apps/api/event": { listen: async () => {} },
      "../ui/dom": { $: () => elem },
      "./daemonRestart": { daemonBadge: noop },
      "./skiffAgent": { noteDaemon: noop },
      "./hosts": hostsMod,
      "./render": { render: noop, scheduleRender: noop },
      "./state": { born: new Set(), gone: new Set(), sessions: new Map(), S: {} },
      "./seen": { quietSeen: noop },
      "../terminal/terminalRuntime": {
        muteInput: (x: boolean) => {
          muted = x;
          mutes.push(x);
        },
        reattachPanes: () => attaches++,
      },
      "../terminal/peek": { reattachPeeks: noop },
      "./hostCaps": {
        loadHostCaps: async () => {},
        hostCan: () => false,
        hostInvoke: async (_: string, cmd: string) => {
          if (cmd === "subscribe_events" && ++subscribes === 1) {
            lost({ payload: { entry: 1, endpoint: "h_dev", host: "fixture", generation: 1 } });
            throw Error("second connection dropped during resubscribe");
          }
          if (cmd === "list_sessions") return [];
        },
      },
    },
    { window: { addEventListener: noop }, document: { hasFocus: () => true }, console: { error: noop }, setTimeout: immediate, Promise, Map, Set },
    "",
  );
  let reconnects = 0;
  hostsMod.watchHostLink(async () => {
    reconnects++;
    await daemon.reconnectRemote();
  }, daemon.hostOnline);
  lost({ payload: { entry: 1, endpoint: "h_dev", host: "fixture", generation: 1 } });
  for (let i = 0; i < 20; i++) await flush();
  assert.equal(reconnects, 2, "the failed recovery ran again");
  assert.equal(subscribes, 2, "events were subscribed again");
  assert.equal(attaches, 1, "panes reattach only in the clean run");
  assert.equal(hostsMod.hostConnected(), true);
  assert.equal(muted, false);
  // Input stayed off until the end: never on between the two runs.
  assert.deepEqual(mutes, [true, true, false]);
});

test("a late ledger reply and terminal subscription cannot reach the next connection", async () => {
  const { sameRoute, advances } = await import("../src/platform/hostRoute.ts");
  const initial = { entry: 1, endpoint: "h_dev", host: "devbox", generation: 1 };
  const listeners = new Map<string, (event: { payload: typeof initial }) => void>();
  let finish!: (rows: string[]) => void;
  const bridge = moduleFromSource("../src/platform/invoke.ts", {
    "./hostRoute": { sameRoute, advances },
    "@tauri-apps/api/event": { listen: async (name: string, run: (event: { payload: typeof initial }) => void) => listeners.set(name, run) },
    "@tauri-apps/api/core": { invoke: async (cmd: string, args?: { route: typeof initial }) => {
      if (cmd === "host_route") return initial;
      assert.equal(cmd, "ledger_rows");
      assert.deepEqual(args?.route, initial);
      return new Promise<string[]>((resolve) => { finish = resolve; });
    } },
  }, {}, "");
  const pending = bridge.invoke("ledger_rows");
  await flush();
  const subscription = bridge.pageRoute();
  const next = { ...initial, generation: 2 };
  listeners.get("skiff:host-route")!({ payload: next });
  finish(["old result"]);
  await assert.rejects(pending, /Host changed/);
  assert.equal(bridge.accepts(subscription), false);
  assert.equal(bridge.accepts(next), true);
  bridge.forgetRoute(next.entry);
  assert.equal(bridge.accepts(next), false);
});

test("disconnect removes only that Host's panes and protects the remaining connection", async () => {
  const routes = [1, 2].map(entry => ({ entry, host: "host-" + entry, endpoint: entry === 1 ? null : "ssh", generation: 1 }));
  const disposed: number[] = [];
  const commands: string[] = [];
  let shown = routes[0];
  const mod = moduleFromSource("../src/app/connections.ts", {
    "../platform/invoke": {
      registerRoute() {}, routeOf: (id: number) => routes.find(r => r.entry === id),
      pageRoute: () => shown,
      invokeAt: async (_route: unknown, command: string) => commands.push(command),
      withinHost(route: typeof shown, run: () => void) { const old = shown; shown = route; try { run(); } finally { shown = old; } },
      forgetRoute() {},
    },
    "../terminal/terminalRuntime": { forgetWebgl() {} },
    "../terminal/terminalState": { panes: new Map([["same-id", {stream: 0, term: { dispose: () => disposed.push(shown.entry) }, el: { remove() {} }}]]) },
    "./render": { scheduleRender() {} },
  }, { clearTimeout, window: { dispatchEvent() {} }, Event }, "\nexports.add = add;");
  const [a,b] = routes.map(r => mod.add(r));
  a.phase = b.phase = "up";
  await mod.disconnect(b);
  await mod.disconnect(a);
  assert.deepEqual(commands, ["disconnect_host"]);
  assert.deepEqual(disposed, [2]);
  assert.equal(mod.connection(1), a);
  assert.equal(mod.connection(2), undefined);
});

test("attention walks live Hosts and a background notification opens its own folded tree", async () => {
  const routes = await import("../src/platform/hostRoute.ts");
  const bridge = moduleFromSource("../src/platform/invoke.ts", { "./hostRoute": routes }, {}, "");
  const model = moduleFromSource("../src/workspace/model.ts", {}, {}, "");
  const hosts = [1, 2, 3].map(entry => ({
    entry, host: "host-" + entry, endpoint: String(entry), generation: 1,
    phase: entry === 3 ? "connecting" : "up", folded: true,
  }));
  const state: any = {};
  bridge.hostStore(() => ({ sessions: new Map(), S: { focused: null } }), (store: object) => Object.assign(state,store));
  for (const host of hosts) {
    bridge.registerRoute(host);
    bridge.showRoute(host);
    state.sessions.set("same", {id:"same", state:"waiting", last_output_at:1});
  }
  bridge.showRoute(hosts[0]);
  state.sessions.set("other", {id:"other", state:"waiting", last_output_at:2});
  state.sessions.set("unread", {id:"unread", state:"idle", unread:true});
  const opened: string[] = [];
  const attention = moduleFromSource("../src/app/attention.ts", {
    "../platform/invoke": bridge, "../platform/hostRoute": routes, "./state": state, "../workspace/model": model,
    "./connections": {
      orderedConnections: () => hosts, connection: (entry: number) => hosts.find(h => h.entry === entry),
      focusConnection: (h: typeof hosts[number]) => bridge.showRoute(h),
    },
    "../terminal/peek": { closePreview() {} },
    "../workspace/missionMotion": { goToSession(id: string) { state.S.focused = id; opened.push(bridge.pageRoute().host + "/" + id); } },
  }, {}, "");
  const counts = attention.liveTrees(attention.hostCounts);
  assert.deepEqual(JSON.parse(JSON.stringify(counts)), [
    {waiting:2,working:0,unread:1}, {waiting:1,working:0,unread:0},
  ]);
  for (let i = 0; i < 4; i++) attention.nextAttention("waiting");
  assert.deepEqual(opened, ["host-1/other", "host-1/same", "host-2/same", "host-1/other"]);
  attention.nextAttention("unread");
  assert.equal(opened.at(-1), "host-1/unread");

  let settle!: () => void;
  let click!: (action: unknown) => void;
  let payload: any;
  const sent: any[] = [];
  const removed: number[] = [];
  const window = { unminimize: async () => {}, show: async () => {}, setFocus: async () => {} };
  const notify = moduleFromSource("../src/app/notify.ts", {
    "../platform/invoke": bridge, "./state": state, "./attention": attention,
    "../i18n": { t: (key: string) => key, tn: (key: string, n: number) => key + n },
    "./waits": await import("../src/app/waits.ts"), "./seen": {hasKeys: () => true},
    "./flatNames": {namesFor: () => () => "host-2/same"}, "./stateQueries": {place: () => null},
    "../workspace/model": {taskTitle: () => "same"}, "../workspace/programStatus": {reported: () => null},
    "@tauri-apps/api/window": {getCurrentWindow: () => window},
    "@tauri-apps/plugin-notification": {
      onAction: async (handler: typeof click) => { click = handler; },
      sendNotification: (notification: unknown) => { payload = notification; sent.push(notification); },
      removeActive: async ([item]: {id: number}[]) => { removed.push(item.id); },
    },
  }, { setTimeout: (fn: () => void) => { settle = fn; } }, "");
  hosts[1].folded = true;
  notify.watchNotificationClicks();
  bridge.withinHost(hosts[1], () => notify.stateMoved("same","waiting"));
  settle();
  assert.equal(bridge.pageRoute().entry, 1);
  notify.watchMoved({ id: "same", state: "idle", watch: { overdue: { count: 1, alert: "001" } } });
  assert.equal(sent.length, 1, "the foreground pane has the keys");
  bridge.withinHost(hosts[1], () => {
    const s = state.sessions.get("same");
    s.watch = { follows: [], overdue: { count: 1 } };
    notify.watchMoved(s);
    assert.equal(sent.length, 1, "the watcher sends its own notification");
    s.watch = { follows: [], overdue: { count: 1, alert: "001" } };
    notify.watchMoved(s);
    notify.watchMoved(s);
    assert.deepEqual(sent.map(n => n.body), ["notify.waiting", "notify.overdue1"]);
    s.watch = { follows: [] };
    notify.watchMoved(s);
    assert.deepEqual(removed, [sent[1].id], "keep the approval notification");
    s.watch.overdue = { count: 1, alert: "001" };
    notify.watchMoved(s);
    assert.equal(sent.length, 2, "registration replay");
    s.watch.overdue.alert = "002";
    notify.watchMoved(s);
    assert.equal(sent.length, 3, "new escalation");
  });
  click({notification:payload});
  assert.equal(opened.at(-1), "host-2/same");
  assert.equal(hosts[1].folded, false);
  const before = opened.length;
  bridge.registerRoute({...hosts[1], generation:2});
  click({notification:payload});
  assert.equal(opened.length, before);
});
