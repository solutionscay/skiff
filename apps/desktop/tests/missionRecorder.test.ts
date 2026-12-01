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
  assert.deepEqual(M.fitLabels(bar.segs.filter((x) => x.state === "waiting").map((x) => ({ x: x.x1, seg: x })), tw).map((p) => p.seg), [wait]);
});

test("minimum widths: a 5-second session shows in a 10-hour window, a short wait keeps 2 px, a short span merges into the stronger neighbor", () => {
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

test("one view: the window follows now at a fixed scale; the navigator moves it back, widens and narrows it, and End returns to live", () => {
  const reach = M.reachOf([undefined], NOW, NOW);
  let w = M.lastN(M.OPEN_LEN, NOW, reach);
  assert.deepEqual(w, { len: HOUR, at: NOW, follow: true });
  const r0 = M.range(w, NOW);
  assert.equal(M.pad(MIN), 30_000);
  // An hour later: the same scale, the now line at the same place.
  const later = NOW + 60 * MIN;
  const r1 = M.range(w, later);
  assert.equal(r1.end - r1.start, r0.end - r0.start);
  assert.equal((later - r1.start) / (r1.end - r1.start), (NOW - r0.start) / (r0.end - r0.start));
  // Left/Right: a tenth back stops following; near now follows again.
  assert.equal(M.pan(w, -6 * MIN, NOW, reach).follow, false);
  w = M.pan(w, -20 * MIN, NOW, reach);
  assert.equal(M.pan(w, 12 * MIN, NOW, reach).follow, false);
  assert.equal(M.pan(w, 14.5 * MIN, NOW, reach).follow, true);
  // A drag back by days: the box keeps its length and stops at the reach's start.
  const back = M.pan(w, -3 * 24 * HOUR, NOW, reach);
  assert.equal(back.len, HOUR);
  assert.equal(M.range(back, NOW).start, NOW - 20 * MIN - 3 * 24 * HOUR - HOUR);
  const far = M.pan(w, -90 * 24 * HOUR, NOW, reach);
  assert.equal(M.range(far, NOW).start, reach);
  // =/-: a following window keeps following; another keeps its middle.
  assert.deepEqual(M.zoom(M.lastN(HOUR, NOW, reach), 1.25, NOW, reach), { len: 1.25 * HOUR, at: NOW, follow: true });
  const mid = back.at - back.len / 2;
  const wide = M.zoom(back, 2, NOW, reach);
  assert.equal(wide.at - wide.len / 2, mid);
  // An edge drag: the left edge back to two days widens a following window, which still follows.
  const cover = M.between(NOW - 2 * 24 * HOUR, NOW, NOW, reach);
  assert.deepEqual(cover, { len: 2 * 24 * HOUR, at: NOW, follow: true });
  // No window is shorter than a minute or longer than the reach.
  assert.equal(M.zoom(w, 1e-6, NOW, reach).len, M.MIN_LEN);
  assert.equal(M.zoom(w, 1e6, NOW, reach).len, NOW - reach);
  // End: back to live, with the same length.
  assert.deepEqual(M.live(back, NOW, reach), { len: HOUR, at: NOW, follow: true });
  // Home: the start of the reach.
  const home = M.settle({ len: HOUR, at: reach + HOUR, follow: false }, NOW, reach);
  assert.equal(M.range(home, NOW).start, reach);
});

test("the reach is the session log's retention: log_days, 30 when the Host does not say, the oldest row when it keeps all", () => {
  const DAY = 24 * HOUR;
  assert.equal(M.reachOf([undefined], NOW, NOW), NOW - 30 * DAY);
  assert.equal(M.reachOf([], NOW, NOW), NOW - 30 * DAY);
  assert.equal(M.reachOf([7], NOW, NOW - DAY), NOW - 7 * DAY);
  // Two Hosts: the longer retention.
  assert.equal(M.reachOf([7, 90], NOW, NOW), NOW - 90 * DAY);
  // 0 keeps all rows: back to the oldest row read, and at least 30 days.
  assert.equal(M.reachOf([0], NOW, NOW - 200 * DAY), NOW - 200 * DAY);
  assert.equal(M.reachOf([0], NOW, NOW - DAY), NOW - 30 * DAY);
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

// ---- Slice C: tasks and send ticks ----

const task = (uid: string, extra: Partial<M.TaskIn> = {}): M.TaskIn => ({
  uid, kind: "task", owner: "web", project: "web", pane_id: null, pane_gen: null, sent: NOW - HOUR, end: null, pending: false, elsewhere: false, plan: null, ...extra,
});
const skippers = () => [live("adm", NOW - 8 * HOUR, { coordinator: true, cwd: "/" }), live("skweb", NOW - 6 * HOUR, { skipper: "web" }), live("skapi", NOW - 6 * HOUR, { skipper: "api", cwd: "/src/api" })];

test("ownership: a worker sits under the owner of its newest task, before the workers with none; with none, under its project by folder", () => {
  const w1 = live("w1", NOW - 3 * HOUR, { cwd: "/src/api" });
  const w2 = live("w2", NOW - 2 * HOUR, { cwd: "/src/api" });
  const w3 = live("w3", NOW - 4 * HOUR, { cwd: "/src/api" });
  const tasks = [
    task("a", { owner: "api", pane_id: "w1", pane_gen: w1.started_at, sent: NOW - 3 * HOUR }),
    // The newest task on w1 is web's: w1 sits under web.
    task("b", { owner: "web", pane_id: "w1", pane_gen: w1.started_at, sent: NOW - 2 * HOUR }),
    task("c", { owner: "grand", pane_id: "w2", pane_gen: w2.started_at, sent: NOW - 2 * HOUR }),
    task("d", { owner: "api", pane_id: "w3", pane_gen: w3.started_at + 1, sent: NOW - HOUR }),
  ];
  const ls = lanes({ live: [...skippers(), w1, w2, w3], tasks });
  const at = (id: string) => ls.find((l) => l.id === id)!;
  assert.equal(at("w1").group, "scope:web");
  assert.equal(at("w2").group, "scope:grand", "Admiral's task: under Admiral");
  assert.equal(at("w3").group, "scope:api", "no task joins (another pane_gen): its folder's project");
  assert.equal(at("w3").tasked, false);
  // In api, a tasked worker sorts before w3, which has none, though w3 is older.
  const w4 = live("w4", NOW - HOUR, { cwd: "/src/api" });
  const ls2 = lanes({ live: [...skippers(), w3, w4], tasks: [task("e", { owner: "api", pane_id: "w4", pane_gen: w4.started_at })] });
  assert.deepEqual(ls2.filter((l) => l.group === "scope:api").map((l) => l.id ?? l.key), ["scope:api", "w4", "w3"]);
});

test("brackets draw at their true times on the lane of the session they join, with a tick from the owner's lane", () => {
  const w = live("w", NOW - 2 * HOUR);
  const tasks = [task("t", { pane_id: "w", pane_gen: w.started_at, sent: NOW - 50 * MIN, end: NOW - 20 * MIN })];
  const ls = lanes({ live: [...skippers(), w], tasks });
  const [m] = M.placeTasks(ls, tasks);
  assert.equal(m.lane, `w:w@${w.started_at}`);
  assert.equal(m.from, "scope:web", "the tick runs from the owning Skipper's lane");
  const start = NOW - HOUR;
  const tw = 1200;
  const x = M.bracketOf(m, start, NOW, NOW, tw, M.minBar(HOUR))!;
  assert.ok(Math.abs(x.x0 - (10 * MIN / HOUR) * tw) < 1e-9, "from the send");
  assert.ok(Math.abs(x.x1 - (40 * MIN / HOUR) * tw) < 1e-9, "to the end");
  assert.equal(x.at, x.x0);
  // Open: it ends at now.
  const open = M.bracketOf({ ...m, end: null }, start, NOW, NOW, tw, 4)!;
  assert.ok(Math.abs(open.x1 - tw) < 1e-9);
  // Out of the window: none.
  assert.equal(M.bracketOf(m, NOW - 10 * MIN, NOW, NOW, tw, 4), null);
  // Admiral's task: the tick runs from Admiral's lane.
  assert.equal(M.placeTasks(ls, [{ ...tasks[0], owner: "grand" }])[0].from, "scope:grand");
});

test("a few-second task shows in a 10-hour window; a task sent before its session started ticks at the session's start", () => {
  const w = live("w", NOW - 5 * HOUR);
  const tasks = [task("t", { pane_id: "w", pane_gen: w.started_at, sent: NOW - 5 * HOUR - 4000, end: NOW - 5 * HOUR + 5000 })];
  const ls = lanes({ live: [...skippers(), w], tasks });
  const [m] = M.placeTasks(ls, tasks);
  assert.equal(m.start, w.started_at, "the session started for it");
  const today = M.range(M.lastN(10 * HOUR, NOW, M.reachOf([], NOW, NOW)), NOW);
  const x = M.bracketOf(m, today.start, today.end, NOW, 1000, M.minBar(today.end - today.start))!;
  assert.ok(x.x1 - x.x0 >= 8, `the bracket is ${x.x1 - x.x0} px`);
});

test("a task sent twice into one session is one bracket; sent again to a new session, a bracket on the new lane; older ledgers join by time", () => {
  const old = sess("w", NOW - 4 * HOUR, { ended_at: NOW - 3 * HOUR });
  const neu = sess("w", NOW - 2 * HOUR);
  const log: M.SessionLog = { sessions: [old, neu], transitions: [] };
  const ls = lanes({ log, asOf: NOW, live: [...skippers(), live("w", neu.started_at)] });
  const marks = M.placeTasks(ls, [
    task("twice", { pane_id: "w", pane_gen: old.started_at, sent: NOW - 3.5 * HOUR, end: NOW - 3.2 * HOUR }),
    task("again", { pane_id: "w", pane_gen: neu.started_at, sent: NOW - HOUR }),
    task("legacy", { pane_id: "w", pane_gen: null, sent: NOW - 3.9 * HOUR, end: NOW - 3.8 * HOUR }),
  ]);
  const on = (uid: string) => marks.find((m) => m.uid === uid)!.lane;
  assert.equal(marks.filter((m) => m.uid === "twice").length, 1);
  assert.equal(on("twice"), `w:w@${old.started_at}`);
  assert.equal(on("again"), `w:w@${neu.started_at}`);
  assert.equal(on("legacy"), `w:w@${old.started_at}`, "no pane_gen: the run that started before the send");
  // No session in the data: no bracket.
  assert.equal(M.placeTasks(ls, [task("none", { pane_id: "zz" })]).length, 0);
});

test("hand-offs draw on the target Skipper's lane with a tick from Admiral's or the fleet Skipper's lane; elsewhere and pending draw on the owner's lane", () => {
  const gs: M.Group[] = [{ scope: "grand", kind: "admiral", name: "Admiral" }, { scope: "fleet:Harbor", kind: "fleet", name: "Harbor" }, ...groups.slice(1)];
  const ls = lanes({ groups: gs, live: skippers() });
  const marks = M.placeTasks(ls, [
    task("h1", { kind: "handoff", owner: "grand", project: "api", sent: NOW - 2 * HOUR, end: NOW - HOUR }),
    task("h2", { kind: "handoff", owner: "fleet:Harbor", project: "web", sent: NOW - 30 * MIN }),
    task("far", { owner: "web", pane_id: "x", elsewhere: true }),
    task("wait", { owner: "api", pending: true }),
  ]);
  const by = (uid: string) => marks.find((m) => m.uid === uid)!;
  assert.deepEqual([by("h1").lane, by("h1").from, by("h1").end], ["scope:api", "scope:grand", NOW - HOUR]);
  assert.deepEqual([by("h2").lane, by("h2").from, by("h2").end], ["scope:web", "scope:fleet:Harbor", null]);
  assert.deepEqual([by("far").lane, by("far").from, by("far").elsewhere], ["scope:web", null, true]);
  assert.deepEqual([by("wait").lane, by("wait").from, by("wait").pending], ["scope:api", null, true]);
});

test("overlapping brackets on one lane stack on two lines; a plan's title leads its first task", () => {
  const w = live("w", NOW - 3 * HOUR);
  const g = w.started_at;
  const ls = lanes({ live: [...skippers(), w] });
  const marks = M.placeTasks(ls, [
    task("a", { pane_id: "w", pane_gen: g, sent: NOW - 2 * HOUR, end: NOW - HOUR, plan: "p" }),
    task("b", { pane_id: "w", pane_gen: g, sent: NOW - 90 * MIN, end: NOW - 80 * MIN, plan: "p" }),
    task("c", { pane_id: "w", pane_gen: g, sent: NOW - 30 * MIN }),
  ]);
  assert.deepEqual(marks.map((m) => [m.uid, m.level, m.planFirst]), [["a", 0, true], ["b", 1, false], ["c", 0, false]]);
});

test("a task's end changes no lane, no group and no order", () => {
  const w = live("w", NOW - 2 * HOUR, { cwd: "/src/api" });
  const v = live("v", NOW - HOUR, { cwd: "/src/api" });
  const sent = task("t", { owner: "web", pane_id: "w", pane_gen: w.started_at, sent: NOW - 90 * MIN });
  const open = lanes({ live: [...skippers(), w, v], tasks: [sent] });
  const done = lanes({ live: [...skippers(), w, v], tasks: [{ ...sent, end: NOW - 10 * MIN }] });
  const shape = (ls: M.Lane[]) => ls.map((l) => [l.key, l.group]);
  assert.deepEqual(shape(done), shape(open));
  const set = M.laneSet(open, NOW - 15 * MIN, NOW, NOW);
  assert.deepEqual(keys(done, M.joinSet(set, done, NOW - 15 * MIN, NOW, NOW)), keys(open, set));
});

// ---- Slice D: Needs you and Results ----

test("Needs you: tasks in NEED in the Ledger's order, then lanes that wait now with no such task, the oldest wait first; ages from the log", () => {
  const sw = sess("w", NOW - 2 * HOUR), sx = sess("x", NOW - 2 * HOUR), sy = sess("y", NOW - 2 * HOUR);
  const log: M.SessionLog = {
    sessions: [sw, sx, sy],
    transitions: [tr("w", NOW - 2 * HOUR, "working"), tr("w", NOW - 10 * MIN, "waiting", { kind: "permission", msg: "Bash" }), tr("x", NOW - 2 * HOUR, "working"), tr("x", NOW - 30 * MIN, "waiting"), tr("y", NOW - 2 * HOUR, "working"), tr("y", NOW - 5 * MIN, "waiting")],
  };
  const ls = lanes({ log, asOf: NOW, live: [live("w", sw.started_at, { state: "waiting" }), live("x", sx.started_at, { state: "waiting" }), live("y", sy.started_at, { state: "waiting" })] });
  const key = (id: string) => ls.find((l) => l.live?.id === id)!.key;
  const lane = (id: string) => ls.find((l) => l.live?.id === id)!;
  // The wait's age: from the log row that began it.
  assert.equal(M.needSince("approval", lane("w"), { updated_at: "2026-11-29T08:00:00Z" }, NOW), NOW - 10 * MIN);
  assert.equal(M.needSince("gone", null, { gone_at: "2026-11-29T09:00:00Z", updated_at: "2026-11-29T08:00:00Z" }, NOW), NOW - HOUR);
  assert.equal(M.needSince("blocked", null, { updated_at: "2026-11-29T08:00:00Z" }, NOW), NOW - 2 * HOUR);
  const tasks: M.NeedTask[] = [
    { key: "need:b", host: "", id: 9, order: 1, lane: null, since: NOW - HOUR },
    { key: "need:a", host: "", id: 12, order: 0, lane: key("w"), since: NOW - 10 * MIN },
    { key: "need:c", host: "", id: 3, order: null, lane: null, since: null },
  ];
  const list = M.needsList(tasks, ls, [""]);
  // The Ledger's order first (a task the Ledger's view leaves out goes after, by send order); the task that waits on w stands for w's lane.
  assert.deepEqual(list.map((n) => n.key), ["need:a", "need:b", "need:c", `need:${key("x")}`, `need:${key("y")}`]);
  assert.deepEqual(list.slice(3).map((n) => n.since), [NOW - 30 * MIN, NOW - 5 * MIN]);
  // Waits only from the live state now: a past wait in the log, or a session that works now, is not listed.
  assert.equal(M.needsList([], lanes({ log, asOf: NOW, live: [live("w", sw.started_at)] }), [""]).length, 0);
});

test("Results: done rows with a result, newest first by updated_at; chips from their fields", () => {
  const row = (id: number, extra: Partial<M.ResultIn> = {}): M.ResultIn => ({ key: `r${id}`, id, kind: "task", state: "done", result_exists: true, updated_at: "2026-11-29T09:00:00Z", ...extra });
  const rows = [
    row(1, { updated_at: "2026-11-29T07:00:00Z" }),
    row(2, { updated_at: "2026-11-29T09:30:00Z" }),
    row(3, { result_exists: false }),
    row(4, { state: "sent" }),
    row(5, { kind: "plan" }),
    row(6, { kind: "handoff", updated_at: "2026-11-29T08:00:00Z" }),
    row(7),
    row(8),
  ];
  assert.deepEqual(M.resultsList(rows).map((r) => r.id), [2, 8, 7, 6, 1]);
  assert.deepEqual(M.resultChips({ outcome: "failed", commit_ref: "3a9e15c7d2", result_exists: true, updated_at: "2026-11-29T09:00:00Z" }), { outcome: "failed", commit: "3a9e15c", result: true, at: NOW - HOUR });
  assert.deepEqual(M.resultChips({ outcome: null, commit_ref: null, result_exists: true, updated_at: "x" }), { outcome: "done", commit: null, result: true, at: null });
});

test("Enter on a row does the Ledger's click, Shift+Enter its icon, maximize the pane of the two", () => {
  const pane = { pane: { id: "p" } }, result = { result: { uid: "u" } }, skipper = { skipper: { id: "s" } };
  // Done: the click is the result, the icon the pane.
  assert.equal(M.pickTarget({ click: result, icon: pane }, false, false), result);
  assert.equal(M.pickTarget<object>({ click: result, icon: pane }, true, false), pane);
  assert.equal(M.pickTarget<object>({ click: result, icon: pane }, false, true), pane);
  // Gone: the Skipper; maximize takes it, as it is no result.
  assert.equal(M.pickTarget<object>({ click: skipper, icon: null }, false, true), skipper);
  assert.equal(M.pickTarget<object>({ click: result, icon: null }, false, true), null);
});

test("the column's rows step in order and stay at the ends", () => {
  const list = ["need:a", "need:b", "res:c"];
  assert.equal(M.stepIn(list, null, 1), "need:a");
  assert.equal(M.stepIn(list, null, -1), "res:c");
  assert.equal(M.stepIn(list, "need:b", 1), "res:c", "Results follow Needs you");
  assert.equal(M.stepIn(list, "res:c", 1), "res:c");
  assert.equal(M.stepIn(list, "need:a", -1), "need:a");
  assert.equal(M.stepIn([], null, 1), null);
});
