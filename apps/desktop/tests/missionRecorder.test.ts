// The Recorder's model (#306): session lanes from the log and the live sessions, the lane set over time, bars, thin lanes and the window.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as M from "../src/workspace/missionControl/recorderModel.ts";

const NOW = Date.parse("2026-11-29T10:00:00Z");
const MIN = 60_000;
const HOUR = 60 * MIN;

const live = (id: string, started: number, extra: Record<string, unknown> = {}): any => ({ id, started_at: started, state: "working", cwd: "/src/web", ...extra });
const groups: M.Group[] = [{ scope: "grand", kind: "admiral", name: "Admiral" }, { scope: "web", kind: "project", name: "web" }, { scope: "api", kind: "project", name: "api" }];

function lanes(extra: Partial<M.LaneInput> = {}): M.Lane[] {
  return M.buildLanes({
    log: null, asOf: 0, live: [], seen: new Map(), opened: NOW - 10 * HOUR, groups,
    projectOf: (cwd, known) => known ?? (cwd.startsWith("/src/web") ? "web" : cwd.startsWith("/src/api") ? "api" : null),
    isAgent: (p) => ["claude", "codex"].includes(p ?? ""), liveAgent: () => true, tasked: new Set(), admiral: "Admiral", ...extra,
  });
}
const sess = (id: string, started: number, extra: Partial<M.LogSession> = {}): M.LogSession => ({ id, started_at: started, cwd: "/src/web", agent: "claude", ...extra });
const tr = (session: string, at: number, state: string, extra: Partial<M.LogTransition> = {}): M.LogTransition => ({ session, at, state, ...extra });
const keys = (ls: M.Lane[], set: Set<string>) => M.shownLanes(ls, set).map((l) => l.key);

test("the lanes are exactly the sessions that overlap the window; a head shows for its workers; a restarted Skipper keeps its lane", () => {
  const log: M.SessionLog = {
    sessions: [
      sess("adm", NOW - 8 * HOUR, { actor: "admiral" }),
      sess("skweb", NOW - 6 * HOUR, { actor: "skipper:web", ended_at: NOW - 5 * HOUR }),
      sess("skweb", NOW - 4 * HOUR, { actor: "skipper:web" }),
      sess("old", NOW - 7 * HOUR, { ended_at: NOW - 6.5 * HOUR }),
      sess("w1", NOW - 3 * HOUR, { ended_at: NOW - 2 * HOUR, cwd: "/src/api", project: "api" }),
      sess("sh", NOW - 3 * HOUR, { agent: "bash" }),
      sess("far", NOW - 2 * HOUR, { cwd: "/elsewhere" }),
    ],
    transitions: [],
  };
  const ls = lanes({ log, asOf: NOW, live: [live("adm", NOW - 8 * HOUR, { coordinator: true }), live("skweb", NOW - 4 * HOUR, { skipper: "web" }), live("sh", NOW - 3 * HOUR)], liveAgent: () => false });
  const web = ls.find((l) => l.key === "scope:web")!;
  assert.equal(web.runs.length, 2, "one lane for the scope, a bar for each session");
  assert.equal(ls.some((l) => l.id === "sh"), false, "a plain shell gets no lane");
  // The last hour: the live sessions and their heads; the ended ones are gone; a worker in no project sits under Other.
  assert.deepEqual(keys(ls, M.laneSet(ls, NOW - HOUR, NOW, NOW)), ["scope:grand", "scope:web", "other", `w:far@${NOW - 2 * HOUR}`]);
  // 3 h back: the api worker shows, with its project head that has no Skipper (no face); `old` does not overlap.
  const back = M.shownLanes(ls, M.laneSet(ls, NOW - 3.5 * HOUR, NOW - 2.5 * HOUR, NOW));
  assert.deepEqual(back.map((l) => l.key), ["scope:grand", "scope:web", "scope:api", `w:w1@${NOW - 3 * HOUR}`]);
  assert.equal(back[2].face, false);
  assert.equal(back[1].face, true);
  // Between the two web Skippers, the scope's lane still shows: its first session ended in the window.
  assert.ok(M.laneSet(ls, NOW - 5.5 * HOUR, NOW - 4.5 * HOUR, NOW).has("scope:web"));
  assert.ok(!M.laneSet(ls, NOW - 4.9 * HOUR, NOW - 4.5 * HOUR, NOW).has("scope:web"));
});

test("a new session appends at the end of its group, and no lane leaves or moves when it starts", () => {
  const a = live("a", NOW - 2 * HOUR);
  const b = live("b", NOW - HOUR, { state: "done" });
  const sk = live("sk", NOW - 3 * HOUR, { skipper: "api", cwd: "/src/api" });
  const seen = new Map<string, M.Point[]>([[M.runKey("b", b.started_at), [{ at: NOW - HOUR, state: "working" }, { at: NOW - 30 * MIN, state: "exit" }]]]);
  const before = lanes({ live: [a, b, sk], seen });
  const set = M.laneSet(before, NOW - 15 * MIN, NOW, NOW);
  assert.ok(!set.has(`w:b@${b.started_at}`), "b ended before the window");
  const shown = keys(before, set);
  // A worker starts in web; b's lane would be gone anyway; the api group keeps its place.
  const c = live("c", NOW - 10);
  const after = lanes({ live: [a, b, sk, c], seen });
  const joined = M.joinSet(set, after, NOW - 15 * MIN, NOW, NOW);
  const order = keys(after, joined);
  assert.deepEqual(order, ["scope:web", `w:a@${a.started_at}`, `w:c@${c.started_at}`, "scope:api"]);
  assert.deepEqual(order.filter((k) => shown.includes(k)), shown, "the other lanes keep their order");
});

test("a task's end changes no lane; an ended session keeps its lane until the sweep passes its exit", () => {
  const w = live("w", NOW - 2 * HOUR, { cwd: "/src/web" });
  const withTask = lanes({ live: [w], tasked: new Set(["w"]), liveAgent: () => false });
  const set = M.laneSet(withTask, NOW - 15 * MIN, NOW, NOW);
  // The task ends: the ledger no longer joins the open session's task now, but it ran an agent (the log says so).
  const log: M.SessionLog = { sessions: [sess("w", w.started_at)], transitions: [tr("w", w.started_at, "start"), tr("w", w.started_at + 1000, "working")] };
  const done = lanes({ log, asOf: NOW, live: [w], liveAgent: () => false });
  assert.deepEqual(keys(done, M.joinSet(set, done, NOW - 15 * MIN, NOW, NOW)), keys(withTask, set));
  // The session exits now: the join keeps its lane; a later sweep (15 min on) drops it.
  const exited = lanes({ log: { ...log, sessions: [sess("w", w.started_at, { ended_at: NOW })], transitions: [...log.transitions, tr("w", NOW, "exit", { cause: "exit" })] }, asOf: NOW, live: [] });
  const kept = M.joinSet(set, exited, NOW - 14 * MIN, NOW + MIN, NOW + MIN);
  assert.ok(kept.has(`w:w@${w.started_at}`));
  assert.ok(!M.laneSet(exited, NOW + MIN, NOW + 16 * MIN, NOW + 16 * MIN).has(`w:w@${w.started_at}`));
});

test("past waits come from the log at their true length, with their kind; a lane enters the window in its state at the window's start", () => {
  const s0 = NOW - 3 * HOUR;
  const log: M.SessionLog = {
    sessions: [sess("w", s0, { ended_at: NOW - HOUR })],
    transitions: [
      tr("w", s0 + 10 * MIN, "working"),
      tr("w", NOW - 2 * HOUR, "waiting", { cause: "report", kind: "permission", msg: "Bash" }),
      tr("w", NOW - 2 * HOUR + 7 * MIN, "working"),
      tr("w", NOW - 90 * MIN, "shell", { code: 0 }),
      tr("w", NOW - HOUR, "exit", { cause: "lost" }),
    ],
  };
  // The view opened after the session ended: the log alone draws it.
  const [lane] = lanes({ log, asOf: NOW, opened: NOW }).filter((l) => l.kind === "worker");
  const start = NOW - 2.5 * HOUR;
  const end = NOW - 0.5 * HOUR;
  const tw = 1200;
  const bar = M.barOf(lane.runs[0], start, end, NOW, tw, M.minBar(end - start))!;
  assert.deepEqual(bar.segs.map((s) => s.state), ["working", "waiting", "working", "shell"]);
  assert.equal(bar.segs[0].x0 + 0, 0, "it enters at the left edge, working as its last row before the window says");
  const wait = bar.segs[1];
  assert.equal(wait.to - wait.from, 7 * MIN, "the wait keeps its true length");
  assert.deepEqual([wait.kind, wait.msg, wait.cause], ["permission", "Bash", "report"]);
  assert.ok(Math.abs(wait.x1 - wait.x0 - (7 * MIN / (end - start)) * tw) < 0.01);
  assert.equal(bar.lost, true);
  assert.ok(Math.abs(bar.x1 - (1.5 * HOUR / (end - start)) * tw) < 0.01, "the bar ends at the exit");
  assert.deepEqual(M.waitLabels([bar], tw).map((p) => p.seg), [wait]);
});

test("minimum widths: a 5-second session shows in a Today window, a short wait keeps 2 px, a short span merges into the stronger neighbor", () => {
  const start = NOW - 10 * HOUR;
  const tw = 1000;
  const least = M.minBar(10 * HOUR);
  assert.equal(least, 8);
  const brief: M.Run = { key: "b", id: "b", start: NOW - 5 * HOUR, end: NOW - 5 * HOUR + 5000, lost: false, points: [{ at: NOW - 5 * HOUR, state: "working" }] };
  const b = M.barOf(brief, start, NOW, NOW, tw, least)!;
  assert.ok(b.x1 - b.x0 >= 8);
  assert.ok(b.segs[b.segs.length - 1].x1 - b.x0 >= 8);
  // 36 s is 1 px here: a 10 s wait keeps 2 px; a 10 s idle between work merges into work.
  const p0 = NOW - 6 * HOUR;
  const run: M.Run = {
    key: "r", id: "r", start: p0, end: null, lost: false, points: [
      { at: p0, state: "working" }, { at: p0 + HOUR, state: "idle" }, { at: p0 + HOUR + 10_000, state: "working" },
      { at: p0 + 2 * HOUR, state: "waiting", cause: "bell" }, { at: p0 + 2 * HOUR + 10_000, state: "idle" },
    ],
  };
  const r = M.barOf(run, start, NOW, NOW, tw, least)!;
  assert.deepEqual(r.segs.map((s) => s.state), ["working", "waiting", "idle"]);
  assert.ok(Math.abs(r.segs[1].x1 - r.segs[1].x0 - M.MIN_WAIT) < 1e-9);
  assert.equal(r.segs[1].to - r.segs[1].from, 10_000);
  // Out of the window: no bar.
  assert.equal(M.barOf(brief, NOW - HOUR, NOW, NOW, tw, 4), null);
});

test("thin lanes: all workers go thin when they do not fit, and back only with four lanes to spare", () => {
  assert.equal(M.thinNext(false, 30, 30), false);
  assert.equal(M.thinNext(false, 31, 30), true);
  assert.equal(M.thinNext(true, 28, 30), true, "fits, but not with four to spare: stays thin");
  assert.equal(M.thinNext(true, 26, 30), false);
  // 40 workers in a 30-lane view: each one a thin lane, none folded away.
  const ws = Array.from({ length: 40 }, (_, i) => live(`w${i}`, NOW - HOUR + i * 1000));
  const ls = lanes({ live: ws });
  const shown = M.shownLanes(ls, M.laneSet(ls, NOW - 15 * MIN, NOW, NOW)).filter((l) => l.kind === "worker");
  assert.equal(shown.length, 40);
  assert.equal(M.thinNext(false, shown.length, 30), true);
});

test("the states the open view saw: a change adds a point, a message alone does not, nothing follows an exit; a lit lane that leaves passes its light up", () => {
  const seen = new Map<string, M.Point[]>();
  const s = live("w", NOW - HOUR, { state: "waiting", waiting_cause: "report", program_status: { state: "blocked", kind: "question", msg: "Which?" } });
  M.track(seen, "k", M.livePoint(s, NOW - 3 * MIN, false));
  M.track(seen, "k", M.livePoint({ ...s, program_status: { ...s.program_status, msg: "Other text" } }, NOW - 2 * MIN, false));
  M.track(seen, "k", M.livePoint({ ...s, state: "working", waiting_cause: null }, NOW - MIN, false));
  M.track(seen, "k", M.livePoint({ ...s, state: "done" }, NOW, false));
  M.track(seen, "k", M.livePoint({ ...s, state: "working" }, NOW + 1, false));
  assert.deepEqual(seen.get("k")!.map((p) => [p.state, p.kind ?? null]), [["waiting", "question"], ["working", null], ["exit", null]]);
  assert.equal(M.livePoint(s, NOW, true).state, "shell");
  // With no log, a lane draws what the view saw from when it opened.
  const [lane] = lanes({ live: [{ ...s, state: "done" }], seen: new Map([[M.runKey("w", s.started_at), seen.get("k")!]]), opened: NOW - 3 * MIN }).filter((l) => l.kind === "worker");
  assert.equal(lane.runs[0].start, NOW - 3 * MIN);
  assert.equal(lane.runs[0].end, NOW);
  const ws = [live("a", NOW - 3 * HOUR), live("b", NOW - 2 * HOUR), live("c", NOW - HOUR)];
  const ls = lanes({ live: ws });
  const all = M.shownLanes(ls, M.laneSet(ls, NOW - MIN, NOW, NOW));
  const without = new Set(all.map((l) => l.key).filter((k) => !k.startsWith("w:b@")));
  assert.equal(M.passLight(all, without, `w:b@${NOW - 2 * HOUR}`), `w:a@${NOW - 3 * HOUR}`);
  without.delete(`w:a@${NOW - 3 * HOUR}`);
  assert.equal(M.passLight(all, without, `w:b@${NOW - 2 * HOUR}`), "scope:web");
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
