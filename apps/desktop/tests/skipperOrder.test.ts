import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

// The real skipperOrder.ts: the list's order and the tree's order stay apart.
const session = (id: string) => ({ id, state: "idle" });
const S: any = { skiffAgent: { folder: "/skipper", skippers_order: [] } };
const projects = [{ name: "a" }, { name: "b", fleet: "web" }, { name: "c", fleet: "web" }, { name: "d" }];
const sections = () => {
  const loose = projects.filter((p) => !p.fleet);
  return [{ fleet: null, projects: loose }, { fleet: "web", projects: projects.filter((p) => p.fleet === "web") }];
};
const wrote: unknown[] = [];
const sessions = new Map();
const O: any = moduleFromSource(
  "../src/workspace/skipperOrder.ts",
  {
    "../app/skiffAgent": {
      projectSkipperOf: (scope: string) => (scope === "c" ? null : session(`s-${scope}`)),
      fleetSkipperOf: (fleet: string) => session(`s-fleet-${fleet}`),
      skiffAgentFolder: () => "/skipper",
      skiffAgentName: () => "Admiral",
      skiffAgentSession: () => session("s-admiral"),
    },
    "../app/hostCaps": { hostInvoke: async (_cap: string, _cmd: string, args: any) => void wrote.push(args.edit) },
    "../app/renderRequest": { render() {} },
    "../app/state": { S, sessions },
    "../ui/alerts": { showError() {} },
    "./tree": { treeSections: sections, showsSkipper: () => true },
  },
  { console },
  "",
);
// Plain arrays: the module runs in its own realm.
const plain = (v: unknown) => JSON.parse(JSON.stringify(v));
const list = () => plain(O.skipperEntries().map((e: any) => e.scope));

test("the Skippers list's order and the tree's order do not change each other", async () => {
  // No stored order: tree order, the Skiff agent first.
  assert.deepEqual(list(), [null, "a", "d", "fleet:web", "b"]);

  // A drag stores the list's order and leaves the tree's as it is.
  const tree = projects.map((p) => p.name);
  await O.moveSkipper("b", "a", "before");
  assert.deepEqual(list(), [null, "b", "a", "d", "fleet:web"]);
  assert.deepEqual(projects.map((p) => p.name), tree);
  assert.deepEqual(plain(wrote), [{ key: "skippers_order", value: ["b", "a", "d", "fleet:web"] }]);

  // A move in the tree leaves the list as it is. A new row comes last.
  projects.reverse();
  projects.push({ name: "new" });
  assert.deepEqual(list(), [null, "b", "a", "d", "fleet:web", "new"]);

  // A stored name with no row is skipped and kept, and takes its place when its row is back.
  S.skiffAgent.skippers_order = ["gone", "b", "c", "a"];
  assert.deepEqual(list().slice(1, 3), ["b", "a"]);
  assert.deepEqual(plain(O.movedScopes(["b", "a", "d"], ["gone", "b", "c", "a"], "d", "b", "before")), ["gone", "d", "b", "c", "a"]);
});


test("the Skippers view includes a live scope absent from the tree", () => {
  sessions.set("hidden", {id:"hidden", skipper:"omitted", state:"waiting"});
  const rows = O.skipperEntries(true);
  assert.equal(rows[0].kind, "admiral");
  assert.equal(rows.find((e: any) => e.scope === "omitted").s.id, "hidden");
});

test("a fleet out of the workspace takes its Skipper out of the list, and back in", () => {
  const stub = new Proxy({}, { get: (_, k) => (k === "__esModule" ? false : () => []) });
  const withStubs = (imports: Record<string, unknown>) => new Proxy(imports, { get: (t, k: string) => t[k] ?? stub });
  const globals = { localStorage: { getItem: () => null, setItem() {}, removeItem() {} }, console };
  const S: any = { skiffAgent: { folder: "/skipper", skippers_order: ["fleet:web", "a"] }, closedProjects: [],
    projects: [{ name: "a", path: "/a", fleet: null }, { name: "b", path: "/b", fleet: "web" }, { name: "c", path: "/c", fleet: "web" }] };
  const sessions = new Map<string, any>([
    ["s-a", { id: "s-a", skipper: "a", state: "idle" }],
    ["s-web", { id: "s-web", skipper: "fleet:web", state: "waiting" }],
    // A live mark the inventory does not list yet.
    ["s-ops", { id: "s-ops", skipper: "fleet:ops", state: "idle" }],
  ]);
  const of = (scope: string) => [...sessions.values()].find((s) => s.skipper === scope) ?? null;
  const tree = moduleFromSource("../src/workspace/tree.ts", withStubs({
    "../app/state": { S, sessions, removing: new Set(), removeErrors: new Map() }, "../app/hosts": { shownHost: () => null },
    "../app/stored": { storedSet: () => new Set() },
  }), globals, "");
  const state = moduleFromSource("../src/workspace/profile/state.ts", withStubs({ "../../app/state": { S }, "../tree": tree }), globals, "");
  const ws = state.createWorkspaceState();
  const membership = moduleFromSource("../src/workspace/profile/membership.ts", withStubs({ "../../app/state": { S } }), globals, "")
    .createMembership(ws, { announce() {}, changed() {}, showView() {} });
  const order = moduleFromSource("../src/workspace/skipperOrder.ts", withStubs({
    "../app/skiffAgent": { projectSkipperOf: of, fleetSkipperOf: (f: string) => of(`fleet:${f}`), skiffAgentFolder: () => "/skipper",
      skiffAgentName: () => "Admiral", skiffAgentSession: () => null },
    "../app/state": { S, sessions }, "./tree": tree,
  }), globals, "");
  const list = (everyProject = false) => plain(order.skipperEntries(true, everyProject).map((e: any) => e.scope));

  // All projects: every Skipper, the live one too, in the stored order.
  assert.deepEqual(list(), [null, "fleet:web", "a", "fleet:ops"]);
  const profile = { projects: ["/a"], fleets: ["web", "ops"], folded_projects: [], folded_fleets: [], selected: null };
  ws.doc = { path: "/w.skiffw", profile, revision: "r", written: JSON.stringify(profile), missing: false, failed: null };
  tree.useTreeView(ws.treeView);
  assert.deepEqual(list(), [null, "fleet:web", "a", "fleet:ops"]);

  // Remove the fleet: its Skipper leaves the list. Its session, the order and the other rows stay.
  membership.fleetWorkspaceEntries("web")[0].run();
  assert.deepEqual(plain(profile.fleets), ["ops"]);
  assert.deepEqual(list(), [null, "a", "fleet:ops"]);
  assert.deepEqual(list(true), [null, "fleet:web", "a", "fleet:ops"], "the pins still find it");
  assert.equal(sessions.get("s-web").state, "waiting");
  assert.deepEqual(plain(S.skiffAgent.skippers_order), ["fleet:web", "a"]);

  // A project of the fleet by itself brings the fleet's Skipper with its head.
  ws.doc.profile.projects.push("/b");
  assert.deepEqual(list(), [null, "fleet:web", "a", "fleet:ops"]);
  ws.doc.profile.projects = ["/a"];

  // Add it back: it takes its stored place again.
  membership.fleetWorkspaceEntries("web")[0].run();
  assert.deepEqual(list(), [null, "fleet:web", "a", "fleet:ops"]);

  // Back to All projects.
  tree.useTreeView(null);
  assert.deepEqual(list(), [null, "fleet:web", "a", "fleet:ops"]);
});
