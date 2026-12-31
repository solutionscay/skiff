import { test } from "node:test";
import assert from "node:assert/strict";
import { flush, moduleFromSource } from "./workspaceHarness.ts";

/** The real `loadProjects`: which calls it makes for each Host and what it
 *  shows. The Tauri side is a fake that answers as the selected Host's data
 *  plane would, or fails as it does when no skiff-host answers. */
function page(o: { remote: boolean; caps: string[]; fail?: string; capsFail?: string; dataPlane?: unknown; skiffAgent?: unknown; ledger?: unknown; S?: any; window?: unknown; imports?: Record<string, unknown>; place?: (s: any) => unknown }) {
  const S: any = o.S ?? { agents: [{ id: "a" }], projects: [], closedProjects: [], projectsError: null, selectedProject: null, dataState: "loading", dataNote: null };
  const calls: string[] = [];
  const projects = [
    { name: "web", path: "/srv/web", closed: false, files: true, theme: "lagoon", worktrees: [{ path: "/srv/web", branch: "main" }] },
    { name: "old", path: "/srv/old", closed: true, worktrees: [] },
  ];
  const mod = moduleFromSource(
    "../src/app/daemon.ts",
    {
      "./badge": { linkLost() {}, listRead() {} },
      "./notify": { watchMoved() {}, stateMoved() {}, sessionGone() {} },
      "../workspace/status": { waitingNow: () => 0 },
      "./connectPanel": { connectAttempt() {}, connectDone() {}, connectFailed() {}, connectWait: async () => {} },
      "@tauri-apps/api/core": {
        invoke: async (cmd: string) => {
          calls.push(cmd);
          if (cmd === "list_projects") {
            if (o.fail) throw o.fail;
            return projects;
          }
        },
        Channel: class {},
      },
      "@tauri-apps/api/event": { listen: async () => {} },
      "./hosts": { isRemote: () => o.remote, hostName: () => "devbox", shownHost: () => (o.remote ? "devbox" : null) },
      "../workspace/profile": { includeNew() {} },
      "./render": { render() {}, scheduleRender() {} },
      "./state": { S, sessions: new Map(), removeErrors: new Map(), OTHER: "\u0000other" },
      "./hostCaps": {
        hostCan: (c: string) => o.caps.includes(c),
        hostInvoke: async () => [],
        loadHostCaps: async () => {
          calls.push("host_capabilities");
          if (o.capsFail) throw o.capsFail;
        },
      },
      "./dataPlane": o.dataPlane ?? {},
      "../terminal/peek": { refreshHostDiff() {} },
      "../diagnostics/stalls": { work() {} },
      "../workspace/files": { filesFrom: (l: any[]) => void calls.push(`files ${l.filter((p) => p.files).map((p) => p.name)}`), reloadFiles() {} },
      "../workspace/changes": { reloadChanges() {} },
      "../appearance/backdrop": { reloadBackdrops: () => void calls.push("backdrops") },
      "../appearance/themes": { projectThemesFrom: (l: any[]) => void calls.push(`themes ${l.filter((p) => p.theme).map((p) => `${p.name}=${p.theme}`)}`) },
      "./skiffAgent": o.skiffAgent ?? { loadSkiffAgent: async () => void calls.push("get_skiff_agent") },
      "../workspace/ledger": o.ledger ?? { loadLedger: async () => void calls.push("ledger_rows") },
      "./stateQueries": { place: o.place ?? (() => null) },
      "../workspace/skipperFace": { loadSkipperAvatars: async () => {} },
      ...o.imports,
    },
    { window: o.window ?? { addEventListener() {} }, document: { hasFocus: () => true }, Promise, Map, Set, console, JSON, performance },
    "",
  );
  return { mod, S, calls };
}

test("a remote Host with a data plane shows its own projects, with their settings from its rows", async () => {
  const p = page({ remote: true, caps: ["projects"] });
  await p.mod.loadProjects();
  assert.deepEqual(p.calls, ["list_projects", "get_skiff_agent", "files web", "themes web=lagoon"]);
  assert.deepEqual(p.S.projects.map((x: any) => x.path), ["/srv/web"]);
  assert.deepEqual(p.S.closedProjects.map((x: any) => x.name), ["old"]);
  assert.equal(p.S.projectsError, null);
  assert.equal(p.S.dataState, "ready");
});

test("an unchanged project refresh keeps both lists and skips the render", async () => {
  let renders = 0;
  const p = page({ remote: true, caps: ["projects"], imports: { "./render": { render: () => renders++ } } });
  await p.mod.loadProjects();
  const { projects, closedProjects } = p.S;
  await p.mod.loadProjects();
  assert.equal(renders, 1);
  assert.equal(p.S.projects, projects);
  assert.equal(p.S.closedProjects, closedProjects);
});

test("a later project refresh renders settings changed by a superseded read", async () => {
  let renders = 0;
  let release: (() => void) | undefined;
  let hold = false;
  const p = page({ remote: true, caps: ["projects"],
    imports: { "./render": { render: () => renders++ } },
    skiffAgent: { async loadSkiffAgent() {
      if (!hold) return;
      hold = false;
      p.S.skiffAgent = { enabled: true };
      await new Promise<void>(resolve => { release = resolve; });
    } },
  });
  await p.mod.loadProjects();
  hold = true;
  const older = p.mod.loadProjects();
  await p.mod.loadProjects();
  release!();
  await older;
  assert.equal(renders, 2);
});

test("a remote Host without a data plane shows its sessions only: no project read at all", async () => {
  const p = page({ remote: true, caps: [] });
  p.S.projects = [{ name: "stale", worktrees: [] }];
  await p.mod.loadProjects();
  // Skipper's settings are still asked of the Host (review M6 P2); no project read.
  assert.deepEqual(p.calls, ["get_skiff_agent", "files "]);
  assert.equal(p.S.projects.length, 0);
  assert.equal(p.S.projectsError, null);
  // Not "loading" forever: the list says it is out of reach, and the data
  // plane check fills in why.
  assert.equal(p.S.dataState, "unavailable");
});

test("this Mac reads its projects and their settings through the data plane, as a remote Host does", async () => {
  const p = page({ remote: false, caps: ["projects"] });
  await p.mod.loadProjects();
  assert.ok(p.calls.includes("list_projects"));
  // Project settings come with the Host's rows.
  for (const c of ["files web", "themes web=lagoon", "get_skiff_agent"]) assert.ok(p.calls.includes(c), c);
  for (const c of ["files_projects", "hidden_changes_projects", "project_themes"]) assert.ok(!p.calls.includes(c), c);
});

test("this Mac without its service still asks, and the cause shows; nothing else stands in", async () => {
  const p = page({ remote: false, caps: [], fail: "The projects service did not start on this computer, so Skiff cannot show the projects. It starts the service again on its own." });
  await p.mod.loadProjects();
  assert.ok(p.calls.includes("list_projects"));
  assert.equal(p.S.projects.length, 0);
  assert.match(p.S.projectsError, /projects service did not start/);
  assert.equal(p.S.dataState, "unavailable");
  assert.match(p.S.dataNote, /projects service did not start/);
});

test("review M4 P2: a failed project or capability read on a live data connection is read again by the next check", async () => {
  // The real dataPlane module over one live connection, and the real page hooks.
  const live = (o: any) => {
    const dataPlane = moduleFromSource(
      "../src/app/dataPlane.ts",
      { "@tauri-apps/api/core": { invoke: async () => ({ ready: true, waiting: false, host_id: "H", instance_id: "i", connection: 1, capabilities: [], message: null }) } },
      { window: { setTimeout() {}, clearTimeout() {} }, Promise },
      "",
    );
    let hooks: any;
    const p = page(Object.assign(o, { remote: true, caps: ["projects"], dataPlane: { watchDataPlane: (h: unknown) => (hooks = h) } }));
    p.mod.followDataPlane();
    const count = (cmd: string) => p.calls.filter((c) => c === cmd).length;
    return { p, o, count, check: () => dataPlane.checkDataPlane(hooks) };
  };
  for (const [what, cmd] of [["fail", "list_projects"], ["capsFail", "host_capabilities"]]) {
    const o: any = { [what]: `the ${cmd} read failed` };
    const l = live(o);
    // The first ready check reads, and that read fails.
    await l.check();
    assert.equal(l.count(cmd), 1, what);
    // Repaired: the next check on the same connection reads again, once.
    o[what] = undefined;
    for (let i = 0; i < 10; i++) await l.check();
    assert.equal(l.count(cmd), 2, what);
    assert.equal(l.p.S.dataState, "ready", what);
    // Each recovery reads the background images again too (review M5 P2).
    assert.equal(l.count("backdrops"), 2, what);
  }
});

/** The real skiffAgent and ledger modules on one fake Host whose capabilities can change. */
function hostModules(caps: string[], S: any, sessions: Map<string, any>, dataPlane: any) {
  const asked: string[] = [];
  const hostInvoke = (cap: string, cmd: string) => {
    if (!caps.includes(cap)) return Promise.reject(new Error(`This Host does not offer ${cap}.`));
    asked.push(cmd);
    if (cmd === "get_skiff_agent") return Promise.resolve({ name: "Mate", agent: "claude", enabled: true, folder: "/home/me/skiff-agent", continue_on_restore: false, tasks: [] });
    return Promise.resolve([{ id: 1, uid: "a1b2c3d4", kind: "task", parent: null, pane_id: null, pane_gen: null, project: "", task: "Notes.", sent_at: "x", title: null, state: "done", updated_at: "x", closed_at: null, result_exists: false }]);
  };
  const skiffAgent = moduleFromSource(
    "../src/app/skiffAgent.ts",
    {
      "@tauri-apps/api/core": { invoke: (cmd: string) => (asked.push(`invoke ${cmd}`), Promise.resolve(null)) },
      "./hostCaps": { hostInvoke },
      "./hosts": { isRemote: () => true, hostName: () => "devbox" },
      "./state": { S, sessions, upsert() {} },
      "./keys": { setSkiffAgentName() {} },
      "../workspace/model": { setMainSkipperName() {} },
      "./renderRequest": { render() {} },
    },
    { Promise, JSON, Map, Set, Date, window: { setTimeout: () => 0 }, clearTimeout() {} },
    "",
  );
  const ledger = moduleFromSource(
    "../src/workspace/ledger.ts",
    {
      "@tauri-apps/api/event": { listen: () => Promise.resolve(() => {}) },
      "../app/hostCaps": { hostCan: () => false, hostInvoke },
      "../app/dataPlane": dataPlane,
      "../app/renderRequest": { render() {} },
      "../app/state": { S, sessions },
      "../app/skiffAgent": skiffAgent,
    },
    { Promise, JSON, Map, Set, setInterval() {}, document: { getElementById: () => null, addEventListener() {} } },
    "\nimport { rows } from \"./ledgerStore\";\nexports.rowsNow = () => rows; exports.errorNow = () => error;",
  );
  return { skiffAgent, ledger, asked };
}

test("review M6 P2: a remote Host's Skipper settings load at boot and recovery, with or without projects", async () => {
  for (const projects of [true, false]) {
    const caps = projects ? ["projects", "skipper"] : ["skipper"];
    const S: any = { agents: [{ id: "a" }], projects: [], closedProjects: [], projectsError: null, selectedProject: null, dataState: "loading", dataNote: null, skiffAgent: null };
    const sessions = new Map<string, any>([["s1", { id: "s1", coordinator: true, state: "idle" }]]);
    const m = hostModules(caps, S, sessions, { dataEpoch: () => 0 });
    // Boot: main.ts calls loadProjects.
    const p = page({ remote: true, caps, S, skiffAgent: m.skiffAgent, ledger: m.ledger });
    await p.mod.loadProjects();
    assert.deepEqual(m.asked, ["get_skiff_agent"], `projects ${projects}`);
    assert.equal(m.skiffAgent.skiffAgentSession()?.id, "s1", "the marked coordinator is Skipper");
    assert.equal(m.skiffAgent.skiffAgentName(), "Mate");
    // Recovery: a new data connection reads the Host's settings again.
    let hooks: any;
    const q = page({ remote: true, caps, S, skiffAgent: m.skiffAgent, ledger: m.ledger, dataPlane: { watchDataPlane: (h: unknown) => (hooks = h) } });
    q.mod.followDataPlane();
    await hooks.reload();
    assert.equal(m.asked.filter((c) => c === "get_skiff_agent").length, 2, `projects ${projects}`);
    // Nothing starts on the remote Host from here.
    assert.ok(!m.asked.some((c) => c.startsWith("invoke")));
  }
});

test("review M6 P2: a ledger refused at startup is read again when the capability comes late, the ledger unchanged", async () => {
  const caps = ["projects"];
  const S: any = { agents: [{ id: "a" }], projects: [], closedProjects: [], projectsError: null, selectedProject: null, dataState: "loading", dataNote: null, skiffAgent: null };
  let connection = 1;
  const dataPlane = moduleFromSource(
    "../src/app/dataPlane.ts",
    { "@tauri-apps/api/core": { invoke: async () => ({ ready: true, waiting: false, host_id: "H", instance_id: "i", connection, capabilities: caps, message: null }) } },
    { window: { setTimeout() {}, clearTimeout() {} }, Promise },
    "",
  );
  const m = hostModules(caps, S, new Map(), dataPlane);
  // Startup: main.ts's startLedger reads once, and the Host refuses.
  m.ledger.startLedger();
  await flush();
  assert.match(String(m.ledger.errorNow()), /does not offer ledger/);
  let hooks: any;
  const p = page({ remote: true, caps, S, skiffAgent: m.skiffAgent, ledger: m.ledger, dataPlane: { watchDataPlane: (h: unknown) => (hooks = h) } });
  p.mod.followDataPlane();
  await dataPlane.checkDataPlane(hooks);
  // The service restarts with the ledger: a new data connection, the same ledger file.
  caps.push("ledger", "skipper");
  connection = 2;
  await dataPlane.checkDataPlane(hooks);
  assert.equal(m.asked.filter((c) => c === "ledger_rows").length, 1, "the ledger read again");
  assert.equal(m.ledger.errorNow(), null, "the startup error is gone");
  assert.equal(m.ledger.rowsNow().length, 1);
});

/** #223: a session in a folder no known project holds, such as a project
 *  `skiff projects add` made while the app ran, reads the projects in full:
 *  once per folder, at most once per UNPLACED_EVERY_MS. */
test("a new session outside every project reads the projects in full, once per folder and rate-limited", async () => {
  const timers: { ms: number; run: () => void }[] = [];
  const S: any = { agents: [{ id: "a" }], projects: [], closedProjects: [], projectsError: null, selectedProject: null, dataState: "ready", dataNote: null };
  const known = new Set(["/srv/web"]);
  const p = page({
    remote: false,
    caps: ["projects"],
    S,
    window: { addEventListener() {}, setTimeout: (run: () => void, ms: number) => timers.push({ ms, run }), clearTimeout() {} },
    place: (s: any) => (known.has(s.cwd) ? { project: { name: "web" } } : null),
    imports: {
      "./state": { S, sessions: new Map(), removeErrors: new Map(), OTHER: "\u0000other", born: new Set(), gone: new Set(), upsert() {} },
      "../terminal/terminal": { ptySized() {} },
      "./skiffAgent": { loadSkiffAgent: async () => {}, skipperCreated() {} },
    },
  });
  const created = (id: string, cwd: string) => p.mod.onEvent({ event: "session_created", session: { id, cwd, role: "shell" } });
  const reads = () => p.calls.filter((c) => c === "list_projects").length;

  created("s1", "/srv/web");
  await flush();
  assert.equal(reads(), 0, "a session in a known project reads nothing");

  created("s2", "/srv/sage");
  await flush();
  assert.equal(reads(), 1, "a folder in no known project reads them all");
  assert.equal(timers.at(-1)?.ms, p.mod.UNPLACED_EVERY_MS);

  created("s3", "/srv/sage");
  created("s4", "/srv/other");
  created("s5", "/srv/third");
  await flush();
  assert.equal(reads(), 1, "within the wait: no read yet");

  // The wait ends: one read for the folders asked meanwhile, then a new wait.
  timers.shift()!.run();
  await flush();
  assert.equal(reads(), 2);
  timers.shift()!.run();
  await flush();
  assert.equal(reads(), 2, "nothing asked during the second wait");

  created("s6", "/srv/sage");
  await flush();
  assert.equal(reads(), 2, "a folder that asked once does not ask again");

  // Not while the projects are out of reach: the data plane check reads them when it answers.
  S.dataState = "unavailable";
  created("s7", "/srv/fresh");
  await flush();
  assert.equal(reads(), 2);
});

/** #327: a project with an error holds no worktree, so a read of the
 *  worktrees that changed never named it, and its error stayed until a
 *  restart. Window focus reads it again, and a fixed folder clears. */
test("window focus reads a project with an error again, and a fixed folder clears", async () => {
  const listeners: Record<string, (() => void)[]> = {};
  const timers: (() => void)[] = [];
  const S: any = {
    agents: [{ id: "a" }], closedProjects: [], projectsError: null, selectedProject: null, dataState: "ready", dataNote: null,
    projects: [
      { name: "web", path: "/srv/web", closed: false, error: null, worktrees: [{ path: "/srv/web", branch: "main" }] },
      { name: "docs", path: "/srv/docs", closed: false, error: "fatal: Unable to read current working directory: Operation not permitted", worktrees: [] },
    ],
  };
  const asked: string[] = [];
  const p = page({
    remote: false,
    caps: ["projects"],
    S,
    window: { addEventListener: (k: string, f: () => void) => (listeners[k] ??= []).push(f), setTimeout: (run: () => void) => timers.push(run), clearTimeout() {} },
    imports: {
      "@tauri-apps/api/core": {
        invoke: async (cmd: string, args: any) => {
          if (cmd !== "get_project") return;
          asked.push(args.name);
          return { name: args.name, path: `/srv/${args.name}`, closed: false, error: null, worktrees: [{ path: `/srv/${args.name}`, branch: "main" }] };
        },
        Channel: class {},
      },
      "./stateQueries": { place: () => null, currentWorktree: () => null, awayPlaces: () => [] },
      "../workspace/model": { isFolder: (x: any) => x.kind === "folder", taskTitle: () => "" },
    },
  });
  void p.mod;
  for (const f of listeners.focus ?? []) f();
  timers.shift()!();
  await flush();
  assert.deepEqual(asked, ["docs"], "only the project with an error: no worktree of web changed");
  assert.equal(S.projects.find((x: any) => x.name === "docs").error, null);
  assert.deepEqual(S.projects.find((x: any) => x.name === "docs").worktrees.map((w: any) => w.path), ["/srv/docs"]);
});
