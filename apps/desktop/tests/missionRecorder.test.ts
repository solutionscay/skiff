// The Recorder's model (#306): bar ends, the state table, "same pane", the follow window and the tick steps.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as M from "../src/workspace/missionControl/recorderModel.ts";

const NOW = Date.parse("2026-11-29T10:00:00Z");
const MIN = 60_000;
const iso = (ms: number) => new Date(ms).toISOString().replace(/\.\d+Z$/, "Z");

let id = 0;
function row(extra: Record<string, unknown> = {}): any {
  id++;
  return {
    id, uid: `u${id}`, kind: "task", owner: "web", parent: null, pane_id: `pane${id}xxxxxxxx`, pane_gen: null, project: "web",
    task: "Do it", sent_at: iso(NOW - 30 * MIN), title: null, state: "sent", updated_at: iso(NOW - 10 * MIN), reported_at: null,
    closed_at: null, bucket: "working", gone_at: null, elsewhere: false, result_exists: false, flushed_at: null, outcome: null, ...extra,
  };
}
const session = (state: string, extra: Record<string, unknown> = {}): any => ({ id: "s", state, started_at: 1, ...extra });
const look = (r: any, st: string, pane: any = null): any => ({ r, st, pane, where: "" });

test("a done bar ends at updated_at, an open one at now", () => {
  const done = row({ state: "done" });
  assert.equal(M.barEnd(done, NOW), NOW - 10 * MIN);
  assert.equal(M.barEnd(row(), NOW), NOW);
  assert.equal(M.taskMarks(look(done, "done"), NOW).bar.end, NOW - 10 * MIN);
});

test("each state draws its row of the state table", () => {
  const marks = (r: any, st: string, s: any = null) => M.taskMarks(look(r, st, s), NOW);
  const m = (r: any, st: string, s: any = null) => { const x = marks(r, st, s); return [x.bar.kind, x.link, x.band]; };
  assert.deepEqual(m(row({ state: "pending" }), "pending"), ["pending", "dotted", false]);
  assert.deepEqual(m(row(), "sent", session("working")), ["working", "solid", false]);
  assert.deepEqual(m(row(), "sent", session("idle")), ["idle", "dotted", false]);
  assert.deepEqual(m(row(), "approval", session("waiting")), ["waiting", "waiting", true]);
  assert.deepEqual(m(row({ state: "blocked" }), "blocked", session("idle")), ["waiting", "waiting", true]);
  for (const st of ["interrupted", "gone", "exited"]) assert.deepEqual(m(row(), st), ["need", "waiting", true], st);
  assert.deepEqual(m(row({ state: "done" }), "done"), ["done", "held", false]);
  assert.deepEqual(m(row({ state: "done", reported_at: iso(NOW) }), "done"), ["done", "quiet", false]);
  const failed = marks(row({ state: "done", outcome: "failed" }), "done");
  assert.deepEqual([failed.bar.kind, failed.chips], ["failed", ["failed"]]);
  assert.deepEqual(marks(row({ state: "done", outcome: "unobserved" }), "done").chips, ["unobserved"]);
  const gone = marks(row({ state: "done", gone_at: iso(NOW) }), "gone");
  assert.deepEqual([gone.bar.kind, gone.chips, gone.band], ["done", ["gone"], false]);
  const away = marks(row({ elsewhere: true }), "sent");
  assert.deepEqual([away.bar.kind, away.chips, away.link], ["idle", ["elsewhere"], "dotted"]);
  // "stalled" only on a working bar, from the program's status now.
  assert.equal(marks(row(), "sent", session("working", { program_status: { state: "working", stalled: true } })).stalled, true);
  // The wait words come from the session while it waits; nothing stays once it ends.
  const wait = marks(row(), "approval", session("waiting", { program_status: { state: "blocked", kind: "permission", msg: "Bash" } }));
  assert.deepEqual(wait.wait, { cause: null, kind: "permission", msg: "Bash" });
  assert.equal(marks(row(), "sent", session("working")).wait, null);
});

test("a row after one on the same pane reads same pane; a hand-off's tasks go to the target's lane", () => {
  const plan = row({ kind: "plan", owner: "grand", pane_id: null });
  const a = row({ parent: plan.uid, owner: "grand", pane_id: "same-pane-1" });
  const b = row({ parent: plan.uid, owner: "grand", pane_id: "same-pane-1" });
  const ho = row({ kind: "handoff", owner: "grand", project: "web", pane_id: "skipper" });
  const k = row({ parent: ho.uid, owner: "web", pane_id: "p9" });
  const units: any[] = [
    { r: plan, st: "sent", kids: [look(a, "sent"), look(b, "sent")], closed: null, working: true },
    { r: ho, st: "sent", look: { ...look(ho, "sent"), kids: [look(k, "approval", session("waiting"))] }, closed: null, working: false },
  ];
  const seeds: M.LaneSeed[] = [{ owner: "grand", kind: "admiral", name: "Admiral", session: null }, { owner: "web", kind: "project", name: "web", session: null }];
  const lanes = M.buildLanes({ units, seeds, session: () => undefined, now: NOW });
  const grand = lanes[0].rows;
  assert.deepEqual(grand.map((x) => [x.kind, x.samePane]), [["request", false], ["task", false], ["task", true], ["request", false]]);
  assert.equal(grand[3].face, "web");
  // The wait under the hand-off: amber up the sender's rail to Admiral.
  assert.equal(grand[3].rail, "waiting");
  const web = lanes[1].rows;
  assert.deepEqual(web.map((x) => [x.kind, x.band]), [["inbound", false], ["task", true]]);
  assert.equal(web[0].face, null);
  // The request line spans the head's sent_at to now while open.
  assert.deepEqual([grand[0].bar.start, grand[0].bar.end], [Date.parse(plan.sent_at), NOW]);
});

test("a following window keeps its length and pad as time passes; back stops it, near now follows again", () => {
  const reach = NOW - 6 * 60 * MIN;
  let w = M.lastN(15 * MIN, NOW);
  const r0 = M.range(w, NOW);
  assert.equal(r0.end - NOW, 54_000);
  assert.equal(M.pad(MIN), 30_000);
  // An hour later: the same scale, the now line at the same place.
  const later = NOW + 60 * MIN;
  const r1 = M.range(w, later);
  assert.equal(r1.end - r1.start, r0.end - r0.start);
  assert.equal((later - r1.start) / (r1.end - r1.start), (NOW - r0.start) / (r0.end - r0.start));
  // A tenth back from a following window stops it.
  assert.equal(M.pan(w, -1.5 * MIN, NOW, reach).follow, false);
  w = M.pan(w, -5 * MIN, NOW, reach);
  assert.equal(w.follow, false);
  assert.equal(M.pan(w, 3 * MIN, NOW, reach).follow, false);
  assert.equal(M.pan(w, 3.6 * MIN, NOW, reach).follow, true);
  assert.equal(M.zoom(M.lastN(15 * MIN, NOW), 1.25, NOW, reach).follow, true);
  // Presets: the last N, Today from midnight, All the reach.
  const midnight = NOW - 10 * 60 * MIN;
  assert.deepEqual(M.preset("1h", w, NOW, reach, midnight), { len: 60 * MIN, at: NOW, follow: true });
  assert.equal(M.preset("today", w, NOW, reach, midnight).len, 10 * 60 * MIN);
  assert.equal(M.preset("all", w, NOW, reach, midnight).len, 6 * 60 * MIN);
  assert.equal(M.presetOf(M.preset("all", w, NOW, reach, midnight), NOW, reach, midnight), "all");
  // Home: the start of the reach.
  const home = M.settle({ len: 15 * MIN, at: reach + 15 * MIN, follow: false }, NOW, reach);
  assert.equal(M.range(home, NOW).start, reach);
});

test("ticks take the round step that gives eight labels or fewer", () => {
  assert.equal(M.tickStep(30_000), 5_000);
  assert.equal(M.tickStep(15 * MIN), 2 * MIN);
  assert.equal(M.tickStep(60 * MIN), 10 * MIN);
  assert.equal(M.tickStep(4 * 60 * MIN), 30 * MIN);
  assert.equal(M.tickStep(24 * 60 * MIN), 3 * 60 * MIN);
  assert.deepEqual(M.ticks(5 * MIN + 1, 20 * MIN, 5 * MIN), [10 * MIN, 15 * MIN, 20 * MIN]);
  assert.deepEqual([M.minBar(60 * MIN), M.minBar(4 * 60 * MIN), M.minBar(8 * 60 * MIN)], [4, 8, 8]);
});

test("Needs you takes the Ledger's order; a wait found on open has no age, a new one counts from when the view saw it", () => {
  const units: any[] = [
    { r: row({ id: 900 }), st: "exited", look: look(row({ id: 900 }), "exited"), closed: null },
    { r: row({ id: 901 }), st: "approval", look: look(row({ id: 901 }), "approval", session("waiting")), closed: null },
    { r: row({ id: 902, state: "blocked" }), st: "blocked", look: look(row({ id: 902, state: "blocked" }), "blocked", session("idle")), closed: null },
    { r: row({ id: 903 }), st: "approval", look: look(row({ id: 903 }), "approval", session("waiting")), closed: null },
  ];
  const lanes = M.buildLanes({ units, seeds: [], session: () => undefined, now: NOW });
  assert.deepEqual(M.needRows(lanes).map((x) => [x.st, x.r.id]), [["approval", 901], ["approval", 903], ["blocked", 902], ["exited", 900]]);
  // Found on open: no age. Seen later: counts from then. Ended: gone, so a later wait counts again.
  let seen = M.waitsSeen(new Map(), ["a"], NOW, true);
  seen = M.waitsSeen(seen, ["a", "b"], NOW + MIN, false);
  assert.deepEqual([...seen], [["a", null], ["b", NOW + MIN]]);
  seen = M.waitsSeen(seen, ["b"], NOW + 2 * MIN, false);
  seen = M.waitsSeen(seen, ["a", "b"], NOW + 3 * MIN, false);
  assert.deepEqual([...seen], [["a", NOW + 3 * MIN], ["b", NOW + MIN]]);
});
