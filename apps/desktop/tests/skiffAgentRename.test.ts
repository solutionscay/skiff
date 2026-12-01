import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

/** #308: the real skiffAgent module over a fake Host. Renders run syncSkiffAgent, as the app's render does; timers run when the test says. */
function page() {
  const clock = { now: 1_000_000 };
  class FakeDate extends Date {
    static now() {
      return clock.now;
    }
  }
  const S: any = { skiffAgent: { name: "Ada", agent: null, folder: "/home/me/skiff-agent", continue_on_restore: false, tasks: [] }, agents: [], projects: [] };
  const sessions = new Map<string, any>([["adm", { id: "adm", name: "Skipper", coordinator: true, state: "idle", started_at: 1, cwd: "/home/me/skiff-agent" }]]);
  const asks: { name: string; done: (ok: boolean) => void }[] = [];
  const hostInvoke = (_cap: string, cmd: string, args: any) => {
    if (cmd !== "rename_session") return Promise.resolve(true);
    return new Promise((resolve, reject) => asks.push({ name: args.name, done: (ok) => (ok ? resolve({ ...sessions.get(args.session), name: args.name }) : reject(new Error("stale route"))) }));
  };
  const timers: { at: number; fn: () => void }[] = [];
  const window = { setTimeout: (fn: () => void, ms: number) => timers.push({ at: clock.now + ms, fn }), clearTimeout() {} };
  const core = { "@tauri-apps/api/core": { invoke: async () => true } };
  const g = { window, Promise, Set, Map, Error, JSON, Date: FakeDate, console: { error() {}, log() {}, warn() {} }, setTimeout, clearTimeout };
  const state = { S, sessions, upsert: () => {}, selectedWorktree: new Map(), removeErrors: new Map(), removing: new Set() };
  const hosts = { isRemote: () => false, hostName: () => "This computer", checkShownHost: () => true };
  let mod: any;
  const render = () => mod.syncSkiffAgent();
  mod = moduleFromSource("../src/app/skiffAgent.ts", {
    ...core, "./hostCaps": { hostCan: () => true, hostInvoke }, "./state": state, "./hosts": hosts,
    "./keys": { setSkiffAgentName: () => {} }, "../workspace/model": { setMainSkipperName: () => {}, scopeName: (x: string) => x }, "./renderRequest": { render },
  }, g, "");
  /** Time passes: each timer due runs. */
  const pass = (ms: number) => {
    clock.now += ms;
    const due = timers.filter((t) => t.at <= clock.now);
    for (const t of due) timers.splice(timers.indexOf(t), 1);
    for (const t of due) t.fn();
  };
  return { mod, S, sessions, asks, pass, settle: () => new Promise((r) => setTimeout(r, 0)) };
}

test("a failed rename of the Skiff agent's session goes again after 30 s on its own, not on each render", async () => {
  const p = page();
  p.mod.syncSkiffAgent();
  assert.deepEqual(p.asks.map((a) => a.name), ["Ada"]);
  p.asks[0].done(false);
  await p.settle();
  // Renders in the next 30 s ask nothing.
  p.pass(10_000);
  p.mod.syncSkiffAgent();
  assert.equal(p.asks.length, 1);
  // At 30 s it goes again with no render of its own; once it takes, no more.
  p.pass(25_000);
  assert.deepEqual(p.asks.map((a) => a.name), ["Ada", "Ada"]);
  p.asks[1].done(true);
  await p.settle();
  assert.equal(p.sessions.get("adm").name, "Ada");
  p.pass(60_000);
  p.mod.syncSkiffAgent();
  assert.equal(p.asks.length, 2);
});

test("a Settings name change waits for the rename that runs, then the new name goes", async () => {
  const p = page();
  p.mod.syncSkiffAgent();
  p.S.skiffAgent.name = "Bea";
  p.mod.syncSkiffAgent();
  assert.deepEqual(p.asks.map((a) => a.name), ["Ada"], "one rename at a time");
  // Ada answers late; then Bea goes, and the last name is Bea.
  p.asks[0].done(true);
  await p.settle();
  assert.deepEqual(p.asks.map((a) => a.name), ["Ada", "Bea"]);
  p.asks[1].done(true);
  await p.settle();
  assert.equal(p.sessions.get("adm").name, "Bea");
});
