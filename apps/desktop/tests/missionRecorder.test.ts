// The Recorder's model (#306): bar ends, the state table, "same pane", the window, the tick steps and the state spans.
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
  // The wait under the hand-off: amber up the sender's rail to Admiral.
  assert.equal(grand[3].rail, "waiting");
  const web = lanes[1].rows;
  assert.deepEqual(web.map((x) => [x.kind, x.band]), [["inbound", false], ["task", true]]);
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
  // Presets: 15m, 1h and 4h are the last N; Today and All grow.
  assert.deepEqual(M.preset("1h", w, NOW, reach), { len: 60 * MIN, at: NOW, follow: true });
  assert.equal(M.presetOf(M.preset("1h", w, NOW, reach)), "1h");
  assert.equal(M.presetOf(M.preset("all", w, NOW, reach)), "all");
  // Home: the start of the reach.
  const home = M.settle({ len: 15 * MIN, at: reach + 15 * MIN, follow: false }, NOW, reach);
  assert.equal(M.range(home, NOW).start, reach);
});

test("closed work folds only when its panes are gone; an open pane stays in place, dimmed", () => {
  const closedAt = iso(NOW - 5 * MIN);
  const ho = row({ kind: "handoff", owner: "grand", project: "web", pane_id: "skipper", state: "done", closed_at: closedAt, bucket: "finished" });
  const k = row({ parent: ho.uid, owner: "web", state: "done", outcome: "succeeded", closed_at: null, bucket: "finished" });
  const unit = (pane: any): any => ({ r: ho, st: "done", look: { ...look(ho, "done"), kids: [look(k, "done", pane)] }, closed: closedAt, working: false });
  const lanesOf = (pane: any, skipper: any) => M.buildLanes({
    units: [unit(pane)], session: () => undefined, now: NOW,
    seeds: [{ owner: "grand", kind: "admiral", name: "Admiral", session: null }, { owner: "web", kind: "project", name: "web", session: skipper }],
  });
  const kinds = (lanes: M.Lane[]) => M.visibleLines(lanes, { lanes: new Map(), runs: new Set() })
    .map((l) => (l.kind === "row" ? l.row.kind : l.kind === "lane" ? `lane${l.folded ? "-folded" : ""}` : l.kind));
  // The task's pane is still an open session: nothing folds, and the done row draws dimmed.
  const open = lanesOf(session("idle"), session("idle"));
  assert.deepEqual(kinds(open), ["lane", "request", "lane", "inbound", "task"]);
  assert.equal(M.quiet(open[1].rows[1]), true);
  assert.equal(M.quietLane(open[1]), true);
  // The pane exited: the run folds. The Skipper still runs, so its lane stays open; Admiral's, with no session, folds.
  assert.deepEqual(kinds(lanesOf(session("done"), session("idle"))), ["lane-folded", "lane", "fold"]);
  // No Skipper, no open pane, closed work: the lane folds to its head.
  assert.deepEqual(kinds(lanesOf(session("done"), null)), ["lane-folded", "lane-folded"]);
});

test("a growing window stays on its start and widens smoothly: now walks right, with no jumps", () => {
  const start = NOW;
  const g = M.growing("today");
  const at = (t: number) => M.range(M.regrow(g, t, start), t);
  const share = (t: number) => { const r = at(t); return (t - r.start) / (r.end - r.start); };
  let prev = at(NOW);
  let prevShare = share(NOW);
  let prevT = NOW;
  // One frame apart, over 30 h: the start holds until 24 h, then moves on with now; the length and now's place change by a hair.
  for (let t = NOW + 16; t < NOW + 30 * 60 * MIN; t += t < NOW + 10 * MIN ? 997 : 61_000) {
    const r = at(t);
    const len = r.end - r.start;
    const step = t - prevT;
    assert.ok(Math.abs(len - (prev.end - prev.start)) <= 1.2 * step + 1, `length jumps at ${t - NOW}`);
    const sh = share(t);
    assert.ok(sh >= prevShare - 1e-9 && sh <= 0.9, `now's place at ${t - NOW}: ${sh}`);
    if (t - NOW < 24 * 60 * MIN * 0.85) assert.ok(r.start <= start && start - r.start <= 0.02 * len + 1);
    prev = r;
    prevShare = sh;
    prevT = t;
  }
  // Now starts near the left and walks right: past half the window within 2 min.
  assert.ok(share(NOW + 5_000) < 0.2);
  assert.ok(share(NOW + 2 * MIN) > 0.5);
  // Past 24 h: the last 24 h, following.
  const far = M.range(M.regrow(g, NOW + 40 * 60 * MIN, start), NOW + 40 * 60 * MIN);
  assert.ok(Math.abs(far.end - far.start - M.GROW_MAX) < 1000);
  assert.equal(M.presetOf(M.regrow(g, NOW + 40 * 60 * MIN, start)), "today");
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

test("the next wait takes the Ledger's order; a bar shows the states the open view saw, each at its true length", () => {
  const units: any[] = [
    { r: row({ id: 900 }), st: "exited", look: look(row({ id: 900 }), "exited"), closed: null },
    { r: row({ id: 901 }), st: "approval", look: look(row({ id: 901 }), "approval", session("waiting")), closed: null },
    { r: row({ id: 902, state: "blocked" }), st: "blocked", look: look(row({ id: 902, state: "blocked" }), "blocked", session("idle")), closed: null },
    { r: row({ id: 903 }), st: "approval", look: look(row({ id: 903 }), "approval", session("waiting")), closed: null },
  ];
  const lanes = M.buildLanes({ units, seeds: [], session: () => undefined, now: NOW });
  assert.deepEqual(M.needRows(lanes).map((x) => [x.st, x.r.id]), [["approval", 901], ["approval", 903], ["blocked", 902], ["exited", 900]]);
  // A task the view saw at work, then asking approval, then at work again.
  const t = row({ id: 950 });
  const at = (st: string, ses: any, now: number) =>
    M.buildLanes({ units: [{ r: t, st, look: look(t, st, ses), closed: null }], seeds: [], session: () => undefined, now })[0].rows[0];
  let h = M.trackStates(new Map(), [at("sent", session("working"), NOW)], NOW, true);
  assert.deepEqual(h.get(at("sent", session("working"), NOW).key), [{ kind: "working", from: Date.parse(t.sent_at), known: false }]);
  h = M.trackStates(h, [at("approval", session("waiting"), NOW + MIN)], NOW + MIN, false);
  const k = at("approval", session("waiting"), NOW + MIN).key;
  assert.equal(M.waitAge(h.get(k), NOW + 2 * MIN), MIN);
  h = M.trackStates(h, [at("sent", session("working"), NOW + 3 * MIN)], NOW + 3 * MIN, false);
  // Work, the wait for its 2 min, then work: the bar's own color is work, the wait draws over it.
  assert.deepEqual(M.spansOf(h.get(k), at("sent", session("working"), NOW + 4 * MIN), NOW + 4 * MIN), [{ kind: "waiting", from: NOW + MIN, to: NOW + 3 * MIN }]);
  // Done: the bar is grey, and keeps its wait.
  const done = { ...at("sent", session("idle"), NOW + 5 * MIN), bar: { start: Date.parse(t.sent_at), end: NOW + 5 * MIN, kind: "done" as const } };
  assert.deepEqual(M.spansOf(h.get(k), done, NOW + 5 * MIN), [{ kind: "waiting", from: NOW + MIN, to: NOW + 3 * MIN }]);
  // A wait already there when the view opened: no age, and one color. A task the view never saw: one color.
  const open = M.trackStates(new Map(), [at("approval", session("waiting"), NOW)], NOW, true);
  assert.equal(M.waitAge(open.get(k), NOW + MIN), null);
  assert.deepEqual(M.spansOf(open.get(k), at("approval", session("waiting"), NOW + MIN), NOW + MIN), []);
  assert.deepEqual(M.spansOf(undefined, at("sent", session("working"), NOW), NOW), []);
});
