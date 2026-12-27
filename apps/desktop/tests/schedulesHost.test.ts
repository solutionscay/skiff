// A schedule's action goes to the Host it was drawn from, also when the person changes Host while the dialog or the call is open. Run: pnpm test
import { test } from "node:test";
import assert from "node:assert/strict";
import { flush, moduleFromSource } from "./workspaceHarness.ts";

const route = (entry: number, host: string, generation = 1) => ({ entry, endpoint: `e${entry}`, host, generation });

/** The real route table, schedule store and actions over two Hosts, A on screen. */
function twoHosts() {
  const sent: string[] = [];
  let answer: (() => void) | null = null;
  const send = (cmd: string, args: any) => {
    sent.push(`${cmd} ${args.args?.join(" ") ?? ""} @${args.route.host}`);
    return cmd === "schedule_call" ? new Promise<void>((ok) => (answer = ok)) : Promise.resolve([]);
  };
  const routes = moduleFromSource("../src/platform/hostRoute.ts", {}, {}, "");
  const invoke = moduleFromSource("../src/platform/invoke.ts", { "@tauri-apps/api/core": { invoke: send }, "@tauri-apps/api/event": {}, "./hostRoute": routes }, { Map, Set, Error }, "");
  const imports = {
    "../platform/invoke": invoke,
    "../app/hostCaps": { hostCan: () => true, hostInvoke: (_: string, cmd: string, args: unknown) => invoke.invoke(cmd, args) },
    "../app/renderRequest": { render() {} },
    "../app/dataPlane": { dataEpoch: () => 0 },
  };
  const store = moduleFromSource("../src/workspace/scheduleStore.ts", imports, { Error }, "");
  const acts = moduleFromSource("../src/workspace/scheduleActions.ts", { ...imports, "../ui/confirm": {}, "./scheduleStore": store }, { Map, Set, Error }, "");
  const [a, b] = [route(1, "A"), route(2, "B")];
  for (const r of [a, b]) invoke.registerRoute(r);
  invoke.showRoute(a);
  return { sent, acts, invoke, a, b, answer: () => answer!() };
}
const s = { uid: "u1", name: "nightly", open: false, paused_at: null };

test("a delete confirmed after a change of Host goes to the schedule's own Host", async () => {
  const t = twoHosts();
  const on = t.invoke.pageRoute();
  t.invoke.showRoute(t.b);
  const done = t.acts.actInPane(s, "rm", on);
  await flush();
  // B has a schedule with the same uid: its buttons stay on.
  assert.equal(t.acts.scheduleActs(s, t.b).remove.off, false);
  t.answer();
  assert.equal(await done, true);
  assert.deepEqual(t.sent, ["schedule_call rm u1 @A"]);
});

test("a change of Host during a call is no failure, and a second click sends nothing", async () => {
  const t = twoHosts();
  const done = t.acts.actInPane(s, "run-now", t.a);
  assert.equal(await t.acts.actInPane(s, "run-now", t.a), false);
  t.invoke.showRoute(t.b);
  t.answer();
  assert.equal(await done, true);
  assert.equal(t.acts.scheduleFailure(s, t.a), null);
  assert.deepEqual(t.sent, ["schedule_call run-now u1 @A"]);
});

test("a Host that went away gets no call, and neither does the one on screen", async () => {
  const t = twoHosts();
  t.invoke.showRoute(t.b);
  t.invoke.forgetRoute(1);
  assert.equal(await t.acts.actInPane(s, "rm", t.a), false);
  assert.match(t.acts.scheduleFailure(s, t.a), /Host changed/);
  assert.deepEqual(t.sent, []);
});

test("a save from a schedule's page keeps what the page does not edit", async () => {
  const t = twoHosts();
  const { fieldFlags, targetFlags } = moduleFromSource("../src/workspace/schedulePage.ts", {
    "../app/hostCaps": {}, "../app/renderRequest": {}, "../app/state": {}, "../app/skiffAgent": { skiffAgentName: () => "Admiral" },
    "../appearance/scheduleFields": { skipperChoices: () => [{ scope: "api", arg: "project:api", name: "api Skipper" }] },
    "../appearance/whenSentence": {}, "../i18n": {}, "../platform/invoke": t.invoke, "../ui/controls": {}, "../ui/dom": {},
    "./ledgerSchedules": {}, "./scheduleActions": t.acts, "./scheduleStore": {}, "./skipperFace": {},
  }, { Map, Set, Error, document: { addEventListener() {} }, window: { addEventListener() {} } }, "");
  // `skiff schedule edit` keeps each field it gets no flag for: the command, its gate and time limit, a pane target.
  const fresh = { to: "type", project: "web", type: "review" };
  const skipper = { to: "skipper", owner: "api" };
  for (const flags of [
    ...[["name", "daily"], ["cron", "0 9 * * *"], ["text", "- one\n-"]].map(([field, value]) => fieldFlags(field, value)),
    // A target goes whole, in one call. Back to a Skipper clears the fresh pane's project.
    targetFlags(fresh, "skipper", false),
    targetFlags(skipper, "type", false),
    targetFlags(skipper, "skipper", false),
    // The project is also the command's folder: no change of target touches it.
    targetFlags(fresh, "skipper", true),
    targetFlags(skipper, "type", true),
  ]) {
    const done = t.acts.editSchedule(s, flags, t.a);
    t.answer();
    await done;
  }
  assert.deepEqual(t.sent.filter((x) => x.startsWith("schedule_call")), [
    "schedule_call edit u1 --name=daily @A",
    "schedule_call edit u1 --cron 0 9 * * * @A",
    "schedule_call edit u1 --text=- one\n-\n @A",
    "schedule_call edit u1 --to type --project=web --type=review @A",
    "schedule_call edit u1 --to skipper --skipper project:api --project= @A",
    "schedule_call edit u1 --to skipper --skipper project:api @A",
    "schedule_call edit u1 --to type --type=review @A",
    "schedule_call edit u1 --to skipper --skipper project:api @A",
  ]);
});
