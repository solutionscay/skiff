import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";

/** #308: the real skiffAgent module over a fake Host whose first rename fails, as on a reconnect with a stale route. */
test("a failed rename of the Skiff agent's session goes again after 30 s, not on each render", async () => {
  let clock = 1_000_000;
  class FakeDate extends Date {
    static now() {
      return clock;
    }
  }
  const S: any = { skiffAgent: { name: "Ada", agent: null, folder: "/home/me/skiff-agent", continue_on_restore: false, tasks: [] }, agents: [], projects: [] };
  const sessions = new Map<string, any>([["adm", { id: "adm", name: "Skipper", coordinator: true, state: "idle", started_at: 1, cwd: "/home/me/skiff-agent" }]]);
  const asks: string[] = [];
  let fail = true;
  const hostInvoke = async (_cap: string, cmd: string, args: any) => {
    if (cmd !== "rename_session") return true;
    asks.push(args.name);
    if (fail) throw new Error("stale route");
    return { ...sessions.get(args.session), name: args.name };
  };
  const core = { "@tauri-apps/api/core": { invoke: async () => true } };
  const g = { window: { setTimeout: () => 0, clearTimeout() {} }, Promise, Set, Map, Error, JSON, Date: FakeDate, console: { error() {}, log() {}, warn() {} }, setTimeout, clearTimeout };
  const state = { S, sessions, upsert: () => {}, selectedWorktree: new Map(), removeErrors: new Map(), removing: new Set() };
  const hosts = { isRemote: () => false, hostName: () => "This computer", checkShownHost: () => true };
  const mod = moduleFromSource("../src/app/skiffAgent.ts", {
    ...core, "./hostCaps": { hostCan: () => true, hostInvoke }, "./state": state, "./hosts": hosts,
    "./keys": { setSkiffAgentName: () => {} }, "../workspace/model": { setMainSkipperName: () => {}, scopeName: (x: string) => x }, "./renderRequest": { render() {} },
  }, g, "");
  const settle = () => new Promise((r) => setTimeout(r, 0));
  mod.syncSkiffAgent();
  await settle();
  assert.deepEqual(asks, ["Ada"]);
  // The next renders ask nothing while 30 s have not passed.
  clock += 10_000;
  mod.syncSkiffAgent();
  await settle();
  assert.deepEqual(asks, ["Ada"]);
  // Then it goes again, and once it takes, no more.
  fail = false;
  clock += 25_000;
  mod.syncSkiffAgent();
  await settle();
  assert.deepEqual(asks, ["Ada", "Ada"]);
  assert.equal(sessions.get("adm").name, "Ada");
  clock += 60_000;
  mod.syncSkiffAgent();
  await settle();
  assert.deepEqual(asks, ["Ada", "Ada"]);
});
