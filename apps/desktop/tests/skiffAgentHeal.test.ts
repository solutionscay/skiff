import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

/** The real skiffAgent module: the Admiral's watcher reports `kind`, and time passes over renders. */
function page(kind: string) {
  const clock = { now: 1_000_000 };
  class FakeDate extends Date {
    static now() {
      return clock.now;
    }
  }
  const S: any = { skiffAgent: { name: "Ada", agent: null, folder: "/home/me/skiff-agent", continue_on_restore: false, tasks: [] }, agents: [], projects: [] };
  const watch = { since: 1, pids: [7], failure: { kind, message: "the person has a draft in its pane", at: 1 } };
  const sessions = new Map<string, any>([["adm", { id: "adm", name: "Ada", coordinator: true, state: "idle", started_at: 1, cwd: "/home/me/skiff-agent", watch }]]);
  const calls: string[] = [];
  const core = { "@tauri-apps/api/core": { invoke: async (cmd: string) => (calls.push(cmd), true) } };
  const window = { setTimeout: () => 0, clearTimeout() {} };
  const g = { window, Promise, Set, Map, Error, JSON, Date: FakeDate, console: { error() {}, log() {}, warn() {} }, setTimeout, clearTimeout };
  const state = { S, sessions, upsert: () => {}, selectedWorktree: new Map(), removeErrors: new Map(), removing: new Set() };
  const hosts = { isRemote: () => false, hostName: () => "This computer", checkShownHost: () => true };
  const mod: any = moduleFromSource("../src/app/skiffAgent.ts", {
    ...core, "./hostCaps": { hostCan: () => true, hostInvoke: async () => true }, "./state": state, "./hosts": hosts,
    "./keys": { setSkiffAgentName: () => {} }, "../workspace/model": { setMainSkipperName: () => {}, scopeName: (x: string) => x }, "./renderRequest": { render: () => {} },
  }, g, "");
  mod.noteDaemon({ connected: true, protocol: 28 });
  /** Renders every 5 s for `ms`. */
  const run = (ms: number) => {
    for (let t = 0; t <= ms; t += 5_000) {
      clock.now += 5_000;
      mod.syncSkiffAgent();
    }
  };
  return { calls, run };
}

test("a watcher that holds its lines for a draft is not restarted", () => {
  const p = page("held");
  p.run(5 * 60_000);
  assert.equal(p.calls.filter((c) => c === "restart_skiff_watch").length, 0);
});

test("a watcher that cannot read the ledger is restarted", () => {
  const p = page("ledger");
  p.run(60_000);
  assert.ok(p.calls.includes("restart_skiff_watch"));
});
