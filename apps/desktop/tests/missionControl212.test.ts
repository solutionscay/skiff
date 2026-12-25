import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

import * as G from "../src/workspace/missionLayout.ts";
import * as Grid from "../src/workspace/missionControl/grid.ts";

function harness() {
  class El {
    dataset: Record<string, string> = {};
    style = { setProperty() {}, getPropertyValue() { return ""; } };
    classes = new Set<string>();
    classList = { add: (c: string) => this.classes.add(c), remove: (c: string) => this.classes.delete(c),
      toggle: (c: string, on: boolean) => on ? this.classes.add(c) : this.classes.delete(c), contains: (c: string) => this.classes.has(c) };
    children: any[] = [];
    value = ""; hidden = false; outerHTML = ""; replacements = 0;
    append(...c: any[]) { this.children.push(...c); }
    appendChild(c: any) { this.children.push(c); return c; }
    querySelectorAll() { return []; }
    querySelector() { return null; }
    setAttribute() {} addEventListener() {} after() {} focus() {} select() {}
    replaceChildren(...c: any[]) { this.children = c; this.replacements++; }
  }
  const h = (_tag: string, cls = "", text = "") => {
    const e = new El();
    e.outerHTML = text;
    e.classes.add(cls);
    if (cls === "mission-canvas") {
      const laidOut = () => { const root = document.body.children[0]; return !root.hidden || root.classList.contains("measuring"); };
      Object.defineProperties(e, {
        clientWidth: { get: () => laidOut() ? 960 : 0 },
        clientHeight: { get() {
          if (!laidOut()) return 0;
          const panels = document.body.children[0].children.filter((p: El) => !p.hidden && p.classes.has("mission-panel"));
          return 700 - panels.reduce((h: number, p: El) => h + (p.classes.has("folded") ? 20 : 200), 0);
        } },
      });
    }
    return e;
  };
  const document = { body: new El(), documentElement: new El(), createElementNS: () => new El(), getElementById: () => null };
  const stored = new Map<string, string>();
  let host: string | null = null;
  const project = { name: "A", worktrees: [] };
  const storage = { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, val: string) => stored.set(key, val) };
  const persistence = moduleFromSource("../src/workspace/missionControl/persistence.ts", {}, { localStorage: storage }, "");
  const render = moduleFromSource("../src/workspace/missionControl/render.ts", {}, {}, "");
  const stalls = { step: (_: string, run: () => void) => run(), viewOpened() {} };
  const interact = moduleFromSource("../src/workspace/missionControl/interact.ts", { "../missionLayout": G, "../../diagnostics/stalls": stalls }, { window: new EventTarget() }, "");
  const routes = [0, 1].map(entry => ({entry, endpoint: entry ? "remote" : null, host: String(entry), generation: 1}));
  const connections = routes.map(r => ({...r, phase: "up"}));
  const session = { id: "same", state: "waiting", title: "shared" };
  const admiral = { id: "admiral", state: "idle", title: "Admiral", coordinator: true };
  const sessions = new Map([[session.id, session], [admiral.id, admiral]]);
  let current = routes[0];
  const opened: string[] = [];
  const dims: ((s: any) => boolean)[] = [];
  const widths: number[] = [];
  const rooms: number[] = [];
  const counts = { layouts: 0, ledgerReads: 0, screenReads: 0 };
  const ledger = { generation: 0 };
  const time = { text: "" };
  const graphRenderer = {
    createRenderer(state: any, _dom: any, hooks: any) {
      dims.push(hooks.dimmed);
      return { prepare(width: number) {
        widths.push(width);
        state.m = hooks.model();
        return { open: 0, least: 0 };
      }, place(room: number) {
        rooms.push(room);
        const sizes = { text: () => 60, card: () => 90, line: () => false, folds: () => false, strip: 0, admiral: 200 };
        state.placed = Grid.layoutGraph(Grid.planGraph(state.m.g, 1200), sizes, 400);
        for (const id of state.placed.cards.keys()) {
          const card = new El();
          card.classList.contains = () => id === session.id;
          state.cards.set(id, card);
        }
        for (const id of state.placed.clusters.keys()) state.clusters.set(id, new El());
      }};
    },
  };
  const imports = {
    "../diagnostics/stalls": stalls,
    "./missionControl/interact": interact, "./missionControl/persistence": persistence, "./missionControl/render": graphRenderer,
    "./missionControl/panel": {createPanel: (state: any) => ({drawPanel() {}, read() { if (state.panelOpen && !state.paused) counts.screenReads++; }})},
    "./missionControl/recorder": { createRecorder: () => ({ root: new El(), draw() {}, run: () => false, show() {}, hide() {}, reset() {} }) },
    "./missionLayout": { ...G, hostFrameLayout: (...args: Parameters<typeof G.hostFrameLayout>) => { counts.layouts++; return G.hostFrameLayout(...args); } },
    "./missionControl/model": { sinceAt: () => undefined, sinceText: () => time.text, matchText: () => "shared" },
    "./model": { fuzzy: (q: string, text: string) => text.includes(q) ? 1 : -1, taskTitle: (s: typeof session) => s.title, agentName: () => "" },
    "../appearance/agentIcon": { agentKind: () => "shell" },
    "./programStatus": { reported: () => null, statusNote: () => "", childrenNote: () => "" },
    "./ledgerStore": ledger,
    "../platform/invoke": { invoke: () => Promise.resolve(), routeOf: (i: number) => routes[i], pageRoute: () => current,
      withinHost: (route: typeof current, run: () => unknown) => {
        const prev = current; current = route;
        try { return run(); } finally { current = prev; }
      }},
    "../app/attention": { hostCounts: () => ({waiting: 1, working: 0}), liveRoute: (r: typeof current) => connections[r.entry].phase === "up" && r === routes[r.entry] },
    "../app/hostsPanel": {hostIcon: () => new El()},
    "../app/connections": {orderedConnections: () => connections, titleOfHost: (c: typeof current) => c.endpoint ?? "local",
      focusConnection: (c: typeof current) => { current = routes[c.entry]; }},
    "./missionMotion": { closeMission: (id: string) => opened.push(current.host + "/" + id) },
    "../ui/tabIcons": { tabIcon: () => new El() },
    "../ui/dom": { h }, "../app/hosts": { hostPrefix: () => current.endpoint ?? "local", hostName: () => host ?? "local" },
    "../app/state": { S: { themes: [], groups: [], projects: [project] }, sessions },
    "../app/hostCaps": { hostCan: () => true },
    "./ledger": {ledgerRows: () => { counts.ledgerReads++; return [{uid: "task-1", kind: "task", pane_id: "same", owner: "grand", title: String(current.host)}]; }},
    "./tree": { treeSections: () => [{ projects: [project] }] },
    "./sidebarLines": { worktreeLines: () => [{ session }] },
    "../app/skiffAgent": { skiffAgentSession: () => admiral, skiffAgentName: () => "Admiral", watcherFailed: () => false },
    "./skipperFace": { faceSig: () => null },
    "./missionControl/state": { indexLedger: () => ({}), failed: () => false },
    "./missionControl/faces": { createFaces: () => ({faceLayer: new El()}) },
    "./missionControl/edges": { mountEdges() {}, drawEdges() {} },
    "../app/keys": { keyLabel: () => "" },
    "../i18n": { t: (key: string) => key, tn: (key: string) => key, upper: (s: string) => s, language: () => "en" },
  };
  const mod = moduleFromSource("../src/workspace/missionControl.ts", imports, {
    document, localStorage: { getItem: (key: string) => stored.get(key) ?? null, setItem: (key: string, val: string) => stored.set(key, val) },
    window: { clearInterval() {}, setInterval() {} }, console, ResizeObserver: class { observe() {} }, getComputedStyle: () => ({ getPropertyValue: () => "1" }),
  }, `export const review = { draw, tick, search, targets, light, nextWaitingCard, openCard, frames };`);
  const state = { panelOpen: true, keptFor: undefined };
  const kept = persistence.createPersistence(state, () => host);
  return { mod, render, dims, stored, kept, state, opened, routes, connections, widths, rooms, counts, ledger, time, session, setHost: (next: string | null) => { host = next; }, El };
}

test("Crew opens at its final size and only lays out again when a board input changes", async () => {
  const { mod, connections, widths, rooms, counts, ledger, time, session } = harness();
  connections.pop();
  await mod.board.prepare("same");
  assert.equal(mod.board.root.hidden, true);
  assert.equal(counts.screenReads, 1);
  mod.board.root.hidden = false;
  mod.board.start();
  assert.deepEqual(widths, [960]);
  assert.deepEqual(rooms, [500]);
  assert.equal(counts.layouts, 1);
  const reads = counts.screenReads;
  Object.assign(session, { last_output_at: 123, output_bytes: 40 });
  mod.review.tick();
  assert.deepEqual([counts.layouts, counts.ledgerReads, counts.screenReads], [1, 1, reads + 1]);
  for (const change of [() => ledger.generation++, () => { time.text = "1 min"; }, () => { session.state = "working"; }]) {
    const before = counts.layouts;
    change();
    mod.review.tick();
    assert.equal(counts.layouts, before + 1);
  }

  const folded = harness();
  folded.connections.pop();
  folded.stored.set("skiff.mission.local", JSON.stringify({ panel: false }));
  await folded.mod.board.prepare("same");
  folded.mod.board.root.hidden = false;
  folded.mod.board.start();
  assert.deepEqual(folded.rooms, [680]);
  assert.equal(folded.counts.screenReads, 0);
});

test("Escape clears search then closes Mission control after focus falls to the body", () => {
  const window = new EventTarget();
  const body = {};
  const document = { activeElement: body };
  const root = Object.assign(new EventTarget(), {
    focus() { document.activeElement = root; },
  });
  const search = Object.assign(new EventTarget(), { value: "shared" });
  let draws = 0;
  let closes = 0;
  const { createKeyboard } = moduleFromSource("../src/workspace/missionControl/interact.ts", {
    "../missionLayout": G,
    "../missionMotion": { closeMission: () => closes++ },
    "../../app/keys": { actionFor: () => null },
  }, { window, document }, "");
  createKeyboard({}, { root, find: new EventTarget(), search }, {
    missionOpen: () => true,
    recorder: () => false,
    draw: () => draws++,
  });

  const escapeFromBody = () => {
    const e = Object.assign(new Event("keydown", { cancelable: true }), { key: "Escape" });
    Object.defineProperty(e, "target", { value: body });
    window.dispatchEvent(e);
    assert.equal(e.defaultPrevented, true);
  };
  escapeFromBody();
  assert.equal(search.value, "");
  assert.equal(draws, 1);
  assert.equal(closes, 0);
  assert.equal(document.activeElement, root);

  document.activeElement = body;
  escapeFromBody();
  assert.equal(closes, 1);
});

test("loading old persistence removes obsolete layout fields", () => {
  const h = harness();
  h.stored.set("skiff.mission.local", JSON.stringify({ folded: ["project:A"], opened: [], panel: false, offs: {}, order: [] }));
  h.kept.loadKept();
  assert.deepEqual(JSON.parse(h.stored.get("skiff.mission.local")!), { panel: false });
});

test("the panel uses a separate key for each Host", () => {
  const h = harness();
  h.stored.set("skiff.mission.local", JSON.stringify({ folded: ["project:A"], panel: false }));
  h.stored.set("skiff.mission.remote", JSON.stringify({ opened: ["project:A"], panel: true }));
  h.kept.loadKept();
  assert.equal(h.state.panelOpen, false);
  h.setHost("remote"); h.kept.loadKept();
  assert.equal(h.state.panelOpen, true);
});

test("unchanged labels do not replace panel nodes", () => {
  const h = harness();
  const el = new h.El();
  const part = new h.El(); part.outerHTML = '<span style="--blink-delay:1s;">A</span>';
  h.render.refill(el, [part]);
  const same = new h.El(); same.outerHTML = '<span style="--blink-delay:2s;">A</span>';
  h.render.refill(el, [same]);
  assert.equal(el.replacements, 1);
});

test("Mission searches both Host frames, visits both waits and rejects a stale card", async () => {
  const { mod, routes, connections, opened } = harness();
  await mod.board.prepare("same");
  const { review } = mod;
  const [local, remote] = [...review.targets.keys()].filter(key => review.targets.get(key).id === "same");
  assert.equal(review.targets.size, 4);
  for (const [entry, frame] of review.frames) {
    assert.equal(frame.state.m.strs.length, 1);
    assert.equal(frame.state.m.strs[0].row.title, String(entry));
    assert.equal(frame.state.m.strs[0].from, "admiral");
    assert.equal(frame.state.m.strs[0].to, "same");
  }
  const first = review.frames.get(0).el.style;
  const second = review.frames.get(1).el.style;
  assert.equal(parseFloat(second.top) - parseFloat(first.top) - parseFloat(first.height), G.HOST_GAP);
  assert.equal(review.nextWaitingCard(), remote);
  review.search.value = "remote:shared";
  review.draw();
  assert.equal([...review.frames.values()].reduce((n, f) => n + (f.state.m.found?.size ?? 0), 0), 1);
  review.openCard(remote, false);
  assert.deepEqual(opened, ["1/same"]);
  routes[1] = {...routes[1], generation: 2};
  review.openCard(remote, false);
  connections[1].phase = "failed";
  review.draw();
  assert.equal(review.frames.size, 2);
  assert.equal(review.frames.get(1).body.inert, true);
  assert.equal(review.nextWaitingCard(), local);
  review.openCard(local, false);
  assert.deepEqual(opened, ["1/same", "0/same"]);
});

test("Mission dims only exited sessions: idle, working and waiting show as they are", async () => {
  const { mod, dims } = harness();
  await mod.board.prepare("same");
  assert.ok(dims.length > 0);
  for (const dimmed of dims) {
    assert.deepEqual(["idle", "working", "waiting", "done"].map(state => dimmed({ id: "same", state })), [false, false, false, true]);
  }
});
