// The Recorder's model (#306): session lanes from the log and the live sessions, the lane set over time, bars, thin lanes and the window.
import { test } from "node:test";
import assert from "node:assert/strict";
import { moduleFromSource } from "./workspaceHarness.ts";
import * as M from "../src/workspace/missionControl/recorderModel.ts";

const NOW = Date.parse("2026-11-29T10:00:00Z");
const MIN = 60_000;
const HOUR = 60 * MIN;

const live = (id: string, started: number, extra: Record<string, unknown> = {}): any => ({ id, started_at: started, state: "working", cwd: "/src/web", ...extra });
const groups: M.Group[] = [{ scope: "grand", kind: "admiral", name: "Admiral" }, { scope: "web", kind: "project", name: "web" }, { scope: "api", kind: "project", name: "api" }];

function lanes(extra: Partial<M.LaneInput> = {}): M.Lane[] {
  return M.buildLanes({
    log: null, live: [], seen: new Map(), opened: NOW - 10 * HOUR, groups,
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
});

test("minimum widths: a 5-second session shows in a 10-hour window, a short wait keeps 2 px, a short span merges into the stronger neighbor", () => {
  const start = NOW - 10 * HOUR;
  const tw = 1000;
  const least = M.minBar(10 * HOUR);
  assert.equal(least, 8);
  const brief: M.Run = { key: "b", id: "b", gen: NOW - 5 * HOUR, start: NOW - 5 * HOUR, end: NOW - 5 * HOUR + 5000, lost: false, points: [{ at: NOW - 5 * HOUR, state: "working" }] };
  const b = M.barOf(brief, start, NOW, NOW, tw, least)!;
  assert.ok(b.x1 - b.x0 >= 8);
  assert.ok(b.segs[b.segs.length - 1].x1 - b.x0 >= 8);
  // 36 s is 1 px here: a 10 s wait keeps 2 px; a 10 s idle between work merges into work.
  const p0 = NOW - 6 * HOUR;
  const run: M.Run = {
    key: "r", id: "r", gen: p0, start: p0, end: null, lost: false, points: [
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

test("overlapping brackets on one lane stack on their lines; a plan's title leads its first task", () => {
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

test("the navigator: a scale with room for both handles; hour ticks on the local hour, day ticks on local midnight, one label every 56 px or more", () => {
  const DAY = 24 * HOUR;
  const sc = M.navScale(NOW - 30 * DAY, NOW, 932, 16, 16);
  assert.equal(sc.x(NOW - 30 * DAY), 16, "the reach starts after the left handle's room");
  assert.equal(sc.x(NOW), 916, "now leaves the right handle's room");
  assert.equal(Math.round(sc.ms(466)), NOW - 15 * DAY);
  // 30 days on 900 px: 2-day steps at local midnight, with the date.
  const offset = -6 * HOUR;
  const days = M.navTicks(NOW - 30 * DAY, NOW, 900, 56, offset);
  assert.equal(days[1].at - days[0].at, 2 * DAY);
  assert.ok(days.length >= 14 && days.length <= 16, `${days.length} day ticks`);
  assert.ok(days.every((d) => d.day && (d.at + offset) % DAY === 0));
  assert.ok((days[1].at - days[0].at) / (30 * DAY) * 900 >= 56);
  // 12 hours on 900 px: hour steps on the local hour; midnight takes the date.
  const hours = M.navTicks(NOW - 12 * HOUR, NOW, 900, 56, offset);
  assert.ok(hours.every((d) => (d.at + offset) % HOUR === 0));
  assert.deepEqual(hours.filter((d) => d.day).map((d) => d.at), hours.filter((d) => (d.at + offset) % DAY === 0).map((d) => d.at));
  assert.ok((hours[1].at - hours[0].at) / (12 * HOUR) * 900 >= 56);
});

// ---- Density at a wide window ----

const SZ: M.LabelSizes = { pad: 12, gap: 6, cutMin: 80, space: 8 };
/** 11px mono at zoom 1: about 6.6 px a character. */
const part = (id: string, text: string, tier: 0 | 1 | 2): M.LabelPart => ({ id, text, tier, w: Math.ceil(text.length * 6.6) + 1 });
const used = (p: M.LabelPlan) => SZ.pad + (p.cut ? p.room - SZ.pad : p.parts.reduce((a, x) => a + x.w, 0) + SZ.gap * (p.parts.length - 1));

test("an 11-day window with dense tasks: no two labels overlap on a lane, and no label is a fragment of a word", () => {
  const DAY = 24 * HOUR;
  const w = live("w", NOW - 11 * DAY);
  // 60 tasks over 11 days, many a few minutes apart, as on the Mac-Mini lanes.
  const titles = ["Deploy API 3.0", "repo", "Result check", "Fix paste confirm, add unblock", "Rooftop ring-out check, close the loop on the vendor", "Redo X shots: real views"];
  const tasks = Array.from({ length: 60 }, (_, i) => task(`t${i}`, { pane_id: "w", pane_gen: w.started_at, sent: NOW - 11 * DAY + (i % 3 === 0 ? i * 4 * HOUR : i * 4 * HOUR + 7 * MIN), end: NOW - 11 * DAY + i * 4 * HOUR + 30 * MIN }));
  const log: M.SessionLog = { sessions: [sess("w", w.started_at)], transitions: [tr("w", w.started_at, "working")] };
  const ls = lanes({ log, asOf: NOW, live: [...skippers(), w], tasks });
  const start = NOW - 11 * DAY, end = NOW + M.pad(11 * DAY), tw = 1500;
  const cands: M.LabelCand[] = M.placeTasks(ls, tasks).map((m, i) => {
    const x = M.bracketOf(m, start, end, NOW, tw, M.minBar(end - start))!;
    return { key: m.key, x: x.x1, prio: 1, order: m.start, parts: [part("title", titles[i % titles.length], 0), part("w0", "failed", 1), part("w1", "Result flushed", 2), part("w2", "3 of 3 reported", 2), part("commit", "3a9e15c", 2)] };
  });
  // A wait on the same lane takes its room first.
  cands.push({ key: "wait", x: 700, prio: 2, order: NOW - 5 * DAY, parts: [part("text", "permission: Bash", 0)] });
  const plan = M.planLabels(cands, tw, SZ);
  assert.ok(plan.length > 1 && plan.length < cands.length, `${plan.length} of ${cands.length} labels draw`);
  assert.ok(plan.some((p) => p.key === "wait"), "the wait keeps its label");
  for (let i = 1; i < plan.length; i++) assert.ok(plan[i - 1].x + used(plan[i - 1]) + SZ.space <= plan[i].x + 1e-9, `labels ${i - 1} and ${i} overlap`);
  for (const p of plan) {
    assert.ok(p.x + used(p) <= tw + 1e-9);
    const c = cands.find((x) => x.key === p.key)!;
    // The title whole, or cut only when it is long and at least 80 px of it show; a cut title takes no other words.
    if (p.cut) assert.ok(c.parts[0].w > SZ.cutMin && p.room - SZ.pad >= SZ.cutMin && p.parts.length === 1, `${c.parts[0].text} cut to ${p.room - SZ.pad}px`);
    else assert.equal(p.parts[0], c.parts[0]);
    for (const x of p.parts) assert.ok(c.parts.includes(x), "each word whole");
  }
});

test("a past wait's label keeps off the work and the bracket after it, and draws over the idle line (#364)", () => {
  const since = NOW - 3 * MIN;
  const resumed = NOW - MIN;
  const { start, end } = M.range({ follow: true, len: 40 * MIN, at: NOW }, NOW);
  const tw = 1780;
  const least = M.minBar(end - start);
  const plan = (next: "working" | "idle", brackets: M.BracketX[] = []) => {
    const log: M.SessionLog = { sessions: [sess("w", NOW - HOUR)], transitions: [tr("w", NOW - HOUR, "working"), tr("w", since, "waiting", { kind: "permission" }), tr("w", resumed, next)] };
    const lane = lanes({ log, asOf: NOW, live: [live("w", NOW - HOUR, { state: next })] }).find((l) => l.kind === "worker")!;
    const { segs } = M.barOf(lane.runs[0], start, end, NOW, tw, least)!;
    assert.deepEqual(segs.map((s) => s.state), ["working", "waiting", next]);
    const cand: M.LabelCand = { key: "w", x: segs[1].x1, prio: 2, order: since, parts: [part("text", "permission: permission prompt", 0)] };
    return M.planLabels([cand], tw, SZ, M.takenSpans(segs, brackets)).map((p) => p.key);
  };
  assert.deepEqual(plan("working"), [], "not over the working bar");
  assert.deepEqual(plan("idle"), ["w"], "the idle line is clear room");
  assert.deepEqual(plan("idle", [M.bracketOf({ start: since, end: null }, start, end, NOW, tw, least)!]), [], "not over a task bracket");
});

test("a finished task shows its name over the idle line after it, and its icon alone where the session works on; the icon covers no wait (#364)", () => {
  const start = NOW - 40 * MIN;
  const ended = NOW - 20 * MIN;
  const tw = 1680;
  const plan = (points: M.Point[]) => {
    const run: M.Run = { key: "r", id: "r", gen: start, start, end: null, lost: false, points: [{ at: start, state: "working" }, ...points] };
    const { segs } = M.barOf(run, start, NOW, NOW, tw, M.minBar(40 * MIN))!;
    const x = M.bracketOf({ start: start + MIN, end: ended }, start, NOW, NOW, tw, 4)!;
    const cand: M.LabelCand = { key: "t", x: x.x1, prio: 1, order: start, parts: [part("title", "Deploy API 3.0", 0)], icon: 10 };
    return M.planLabels([cand], tw, SZ, M.takenSpans(segs, [x])).map((p) => [p.icon ? "icon" : p.parts[0].text, Math.round(p.x), p.icon ? p.room : 0]);
  };
  assert.deepEqual(plan([{ at: ended, state: "idle" }]), [["Deploy API 3.0", 840, 0]]);
  assert.deepEqual(plan([]), [["icon", 840, 10]], "at the seam, over the work that goes on");
  // A wait 5 s (3.5 px) after the end: the slot ends at the wait. A wait over the end: no icon.
  assert.deepEqual(plan([{ at: ended + 5000, state: "waiting" }]), [["icon", 834, 10]]);
  assert.deepEqual(plan([{ at: ended - 5000, state: "waiting" }]), []);
});

test("labels: a short title fits whole or does not draw; tier 2 words drop before tier 1; the lit label claims its room first", () => {
  const c = (key: string, x: number, parts: M.LabelPart[], prio = 1, order = x): M.LabelCand => ({ key, x, prio, order, parts });
  // "repo" needs 12 + 28 px: with 30 px before the next label, it does not draw.
  const repo = c("a", 0, [part("title", "repo", 0)]);
  const next = c("b", 38, [part("title", "Finish work", 0)], 1, 0);
  assert.deepEqual(M.planLabels([repo, next], 400, SZ).map((p) => p.key), ["b"], "the newer label wins; the older one has no fragment");
  assert.deepEqual(M.planLabels([{ ...repo, prio: 3 }, next], 400, SZ).map((p) => p.key), ["a"], "the lit one wins");
  // Room for the title and "failed" but not "Result flushed": the tier 2 word drops.
  const words = [part("title", "Deploy", 0), part("flushed", "Result flushed", 2), part("failed", "failed", 1)];
  const room = SZ.pad + words[0].w + SZ.gap + words[2].w + 10;
  const [p] = M.planLabels([c("d", 0, words)], room, SZ);
  assert.deepEqual(p.parts.map((x) => x.id), ["title", "failed"]);
  // Too little room for a short title: nothing.
  assert.deepEqual(M.planLabels([c("e", 0, [part("title", "Deploy API 3.0", 0)])], 60, SZ), []);
  // A long title with 80 px or more: cut, with no other words.
  const long = M.planLabels([c("f", 0, [part("title", "Rooftop ring-out check, close the loop", 0), part("x", "failed", 1)])], 120, SZ);
  assert.equal(long[0].cut, true);
  assert.deepEqual(long[0].parts.map((x) => x.id), ["title"]);
  assert.deepEqual(M.planLabels([c("g", 0, [part("title", "Rooftop ring-out check, close the loop", 0)])], 80, SZ), [], "less than 80 px of a long title: nothing");
});

test("send ticks closer than 6 px from one sender merge into one tick with their count; ticks from two senders stay apart", () => {
  const tk = (x: number, from = "scope:web", y0 = 10, y1 = 50, pending = false): M.Tick => ({ x, from, y0, y1, pending });
  const fence = Array.from({ length: 30 }, (_, i) => tk(400 + i * 2, "scope:web", 10, 50 + i));
  const out = M.mergeTicks([...fence, tk(500), tk(503, "scope:grand", 0, 20), tk(800, "scope:web", 10, 50, true)], 6);
  assert.deepEqual(out.map((t) => [t.x, t.from, t.count]), [[458, "scope:web", 30], [500, "scope:web", 1], [503, "scope:grand", 1], [800, "scope:web", 1]]);
  assert.deepEqual([out[0].y0, out[0].y1], [10, 79], "the merged tick spans all its ends");
  assert.equal(out[3].pending, true);
  for (const from of ["scope:web", "scope:grand"]) {
    const xs = out.filter((t) => t.from === from).map((t) => t.x);
    for (let i = 1; i < xs.length; i++) assert.ok(xs[i] - xs[i - 1] >= 6);
  }
});

test("the axis and the readout show dates across days; durations over 48 h in days and hours", () => {
  const DAY = 24 * HOUR;
  const off = -6 * HOUR;
  const midnight = Date.parse("2026-11-29T06:00:00Z");
  // An 11-day window takes a day step: every tick is a date.
  const step = M.tickStep(11 * DAY);
  assert.ok(step >= DAY);
  assert.equal(M.axisKind(midnight + 2 * DAY, step, false, off), "date");
  // An hour step: the date at midnight and on the first tick, else the time.
  assert.equal(M.axisKind(midnight, HOUR, false, off), "date");
  assert.equal(M.axisKind(midnight + 3 * HOUR, HOUR, true, off), "datetime");
  assert.equal(M.axisKind(midnight + 3 * HOUR, HOUR, false, off), "time");
  // The readout: dates when the window crosses a local midnight.
  assert.equal(M.crossesDay(midnight + HOUR, midnight + 5 * HOUR, off), false);
  assert.equal(M.crossesDay(midnight - HOUR, midnight + HOUR, off), true);
  assert.equal(M.crossesDay(NOW - (269 * HOUR + 29 * MIN), NOW, off), true);
  assert.deepEqual(M.durParts(269 * HOUR + 29 * MIN), { d: 11, h: 5, m: 0, s: 0 });
  assert.deepEqual(M.durParts(48 * HOUR), { d: 0, h: 48, m: 0, s: 0 });
  assert.deepEqual(M.durParts(4 * HOUR + 4 * MIN), { d: 0, h: 4, m: 4, s: 0 });
});

// ---- The navigator's strip and direct moves ----

const DAY = 24 * HOUR;
const REACH = { s: NOW - 30 * DAY, e: NOW + 30_000 };
const len = (c: { s: number; e: number }) => c.e - c.s;

test("with no kept span the strip opens on the shortest the window half fills: 15m → 6 h, 3 h → 1 d, 2 d → 7 d, 10 d → the reach", () => {
  for (const [w, want] of [[15 * MIN, 6 * HOUR], [3 * HOUR, DAY], [2 * DAY, 7 * DAY], [10 * DAY, 30 * DAY]] as const) {
    const r = M.range(M.lastN(w, NOW, REACH.s), NOW);
    const c = M.navContext(null, r, true, { ...REACH, e: r.end }, M.navPick(r.end - r.start));
    assert.ok(Math.abs(len(c) - want) <= M.pad(w), `${w / MIN} min: the strip spans ${len(c) / HOUR} h`);
    assert.equal(c.e, r.end, "the strip ends where the window ends");
  }
});

test("a drag on the strip never moves the strip: an edge stops at the strip's end, the other edge holds", () => {
  const w0: M.Win = { len: HOUR, at: NOW - 3 * HOUR, follow: false };
  const r0 = M.range(w0, NOW);
  const c = M.navContext(null, r0, false, REACH, 6 * HOUR);
  // The left edge goes back 10 h on a 6 h strip: it stops at the strip's start, and the right edge stays.
  for (let i = 1; i <= 60; i++) {
    const r = M.range(M.navDrag(w0, "l", -i * 10 * MIN, c, false, NOW), NOW);
    assert.ok(r.start >= c.s - 1, "inside the strip");
    assert.ok(Math.abs(r.end - r0.end) < 1, "the right edge holds");
    assert.ok(Math.abs(r.start - Math.max(c.s, r0.start - i * 10 * MIN)) < 1, "the left edge is at the pointer");
  }
  // The right edge the same way; no snap to now.
  for (let i = 1; i <= 60; i++) {
    const w = M.navDrag(w0, "r", i * 10 * MIN, c, false, NOW);
    const r = M.range(w, NOW);
    assert.ok(r.end <= c.e + 1 && Math.abs(r.start - r0.start) < 1);
    assert.equal(w.follow, false);
  }
  // A short window resized in small steps moves by those steps.
  const small: M.Win = { len: 5 * MIN, at: NOW - 20 * MIN, follow: false };
  const cs = M.navContext(null, M.range(small, NOW), true, { ...REACH, e: NOW + M.pad(small.len) }, 6 * HOUR);
  const rs = M.range(small, NOW);
  for (let i = 1; i <= 10; i++) {
    const r = M.range(M.navDrag(small, "r", i * MIN, cs, true, NOW), NOW);
    assert.ok(Math.abs(r.end - (rs.end + i * MIN)) < 1 && Math.abs(r.start - rs.start) < 1, "no jump");
  }
});

test("the box moves inside the strip and stops at its ends; at the end of a strip that ends at now it follows", () => {
  const w0: M.Win = { len: HOUR, at: NOW - 3 * HOUR, follow: false };
  const tailC = M.navContext(null, M.range(w0, NOW), true, REACH, 6 * HOUR);
  assert.equal(tailC.e, REACH.e);
  const back = M.range(M.navDrag(w0, "box", -DAY, tailC, true, NOW), NOW);
  assert.ok(Math.abs(back.start - tailC.s) < 1, "the box stops at the strip's start");
  const fwd = M.navDrag(w0, "box", DAY, tailC, true, NOW);
  assert.equal(fwd.follow, true);
  assert.ok(Math.abs(fwd.len - HOUR) < MIN);
});

test("the arrows move the strip half its span inside the reach, and the window stays in it", () => {
  const w0 = M.lastN(HOUR, NOW, REACH.s);
  const reach = { ...REACH, e: M.range(w0, NOW).end };
  const c0 = M.navContext(null, M.range(w0, NOW), true, reach, 6 * HOUR);
  const c1 = M.navShift(c0, -1, reach);
  assert.equal(c1.s, c0.s - 3 * HOUR);
  assert.equal(len(c1), 6 * HOUR);
  const w1 = M.navKeep(w0, c1, false, NOW);
  const r1 = M.range(w1, NOW);
  assert.equal(w1.follow, false);
  assert.ok(Math.abs(r1.end - c1.e) < 1 && Math.abs(w1.len - HOUR) < MIN, "the window keeps its length at the strip's end");
  assert.deepEqual(M.navContext(c1, r1, false, reach, 6 * HOUR), c1, "the strip stays where the arrow put it");
  // Later again: back at now, the strip stops and the window follows.
  const c2 = M.navShift(c1, 1, reach);
  assert.deepEqual(c2, c0);
  assert.deepEqual(M.navShift(c2, 1, reach), c2);
  assert.equal(M.navKeep(M.navDrag(w1, "box", DAY, c1, false, NOW), c2, true, NOW).follow, false);
  // At the reach's start the strip stops.
  let c = c1;
  for (let i = 0; i < 400; i++) c = M.navShift(c, -1, reach);
  assert.equal(c.s, REACH.s);
});

test("a shorter span takes a longer window down to its length; a window moved from the lanes takes the strip with it", () => {
  const w0: M.Win = { len: 2 * DAY, at: NOW - 3 * DAY, follow: false };
  const r0 = M.range(w0, NOW);
  const c = M.navContext(null, { start: r0.end - 6 * HOUR, end: r0.end }, false, REACH, 6 * HOUR);
  const r = M.range(M.navKeep(w0, c, false, NOW), NOW);
  assert.ok(Math.abs(r.end - r0.end) < 1 && Math.abs(r.end - r.start - 6 * HOUR) < 1);
  assert.equal(M.navGrow(6 * HOUR, r.end - r.start), 6 * HOUR, "the span stays");
  // A lane move back by a day: the strip goes as far as it must.
  const w1 = M.pan(M.navKeep(w0, c, false, NOW), -DAY, NOW, REACH.s);
  const c1 = M.navContext(c, M.range(w1, NOW), false, REACH, 6 * HOUR);
  assert.equal(c1.s, M.range(w1, NOW).start);
  assert.equal(len(c1), 6 * HOUR);
  // A window zoomed past the span takes the next span that holds it.
  assert.equal(M.navGrow(6 * HOUR, 7 * HOUR), DAY);
  assert.equal(M.navGrow(DAY, 7 * HOUR), DAY);
  assert.equal(M.navGrow(7 * DAY, 8 * DAY), Infinity);
});

test("the box shows the window's length when it is at least as wide as the text", () => {
  // "15m" at 11 px: about 31 px of text.
  assert.equal(M.lenFits(12, 3, 11), false, "a box at its least width hides it");
  assert.equal(M.lenFits(60, 3, 11), true);
  assert.equal(M.lenFits(40, "2d 5h".length, 11), false);
  assert.deepEqual(M.durParts(15 * MIN), { d: 0, h: 0, m: 15, s: 0 });
  assert.deepEqual(M.durParts(3 * HOUR), { d: 0, h: 3, m: 0, s: 0 });
});

test("Ctrl+wheel zooms around the pointer: the time under it keeps its place", () => {
  const reach = NOW - 30 * 24 * HOUR;
  const w: M.Win = { len: HOUR, at: NOW - 5 * HOUR, follow: false };
  const r = M.range(w, NOW);
  const anchor = r.start + 0.25 * (r.end - r.start);
  const share = (x: M.Win) => { const q = M.range(x, NOW); return (anchor - q.start) / (q.end - q.start); };
  const out = M.zoomAt(w, 2, anchor, NOW, reach);
  assert.equal(out.len, 2 * HOUR);
  assert.ok(Math.abs(share(out) - 0.25) < 1e-9);
  const inn = M.zoomAt(w, 0.5, anchor, NOW, reach);
  assert.equal(inn.len, 30 * MIN);
  assert.ok(Math.abs(share(inn) - 0.25) < 1e-9);
  // Zoomed in at now on a following window: it still follows.
  const f = M.lastN(HOUR, NOW, reach);
  assert.equal(M.zoomAt(f, 0.5, NOW, NOW, reach).follow, true);
});

test("a sideways drag on the lanes moves the window with the content; a press without movement stays a click", () => {
  const reach = NOW - 30 * 24 * HOUR;
  const w: M.Win = { len: HOUR, at: NOW - 5 * HOUR, follow: false };
  const tw = 1000;
  const r = M.range(w, NOW);
  // Dragging the lanes 100 px to the right shows earlier time: a tenth of the range back.
  const back = M.panPx(w, 100, tw, NOW, reach, true);
  assert.ok(Math.abs((w.at - back.at) - 0.1 * (r.end - r.start)) < 1e-6);
  assert.equal(back.len, w.len);
  // Shift+wheel and a sideways trackpad scroll go the way of the delta: forward.
  assert.ok(M.panPx(w, 100, tw, NOW, reach, false).at > w.at);
  // Under 4 px, or more up and down than sideways: a click, which still selects.
  assert.equal(M.laneDrag(3, 0), false);
  assert.equal(M.laneDrag(2, 1), false);
  assert.equal(M.laneDrag(10, 30), false);
  assert.equal(M.laneDrag(6, 2), true);
  assert.equal(M.laneDrag(-6, 0), true);
});

test("#308: three overlapping brackets take three lines; a bracket takes the first line free at its send", () => {
  const w = live("w", NOW - 3 * HOUR);
  const g = w.started_at;
  const ls = lanes({ live: [...skippers(), w] });
  const marks = M.placeTasks(ls, [
    task("a", { pane_id: "w", pane_gen: g, sent: NOW - 2 * HOUR }),
    task("b", { pane_id: "w", pane_gen: g, sent: NOW - 100 * MIN, end: NOW - 50 * MIN }),
    task("c", { pane_id: "w", pane_gen: g, sent: NOW - 90 * MIN }),
    // Line 1 is free again after b ends: d takes it, not line 2 or 0.
    task("d", { pane_id: "w", pane_gen: g, sent: NOW - 40 * MIN }),
  ]);
  assert.deepEqual(marks.map((m) => [m.uid, m.level]), [["a", 0], ["b", 1], ["c", 2], ["d", 1]]);
});

test("#308: with no session log, a task sent before the view opened keeps its bracket on its running session", () => {
  const w = live("w", NOW - 3 * HOUR);
  // The view opened an hour ago: the lane starts there, and the run keeps its generation.
  const ls = lanes({ live: [...skippers(), w], opened: NOW - HOUR });
  const lane = ls.find((l) => l.id === "w")!;
  assert.equal(lane.runs[0].start, NOW - HOUR);
  assert.equal(lane.runs[0].gen, w.started_at);
  const marks = M.placeTasks(ls, [task("a", { pane_id: "w", pane_gen: w.started_at, sent: NOW - 2 * HOUR, owner: "web" })]);
  assert.equal(marks.length, 1);
  assert.equal(marks[0].lane, lane.key);
  assert.equal(marks[0].start, NOW - HOUR, "it draws from where the lane starts");
});

test("#308: a cut reply covers only its newest rows; the range before stays unread, draws hatched, and is read next", () => {
  const from = NOW - 4 * HOUR;
  // The Host cut the reply: it holds the last hour and the state at its start.
  const cutLog: M.SessionLog = {
    sessions: [sess("w", NOW - 5 * HOUR)],
    transitions: [tr("w", NOW - 3 * HOUR, "waiting", { cause: "bell" }), tr("w", NOW - 30 * MIN, "working")],
    truncated: true, covered_from: NOW - HOUR,
  };
  const covered = M.coveredFrom(cutLog, from, NOW);
  assert.equal(covered, NOW - HOUR);
  let pieces = M.addPiece([], { from: covered, to: NOW, minMs: 1000, log: cutLog });
  // The uncovered range is what the next read asks for.
  assert.deepEqual(M.unread(pieces, from, NOW, 1000), [[from, NOW - HOUR]]);
  // Until then the bar draws it hatched, not idle.
  const log = M.joinPieces(pieces)!;
  const ls = lanes({ log });
  const run = ls.find((l) => l.id === "w")!.runs[0];
  const gaps = M.unread(pieces, from, NOW);
  const bar = M.barOf(run, from, NOW, NOW, 400, 4, 0, gaps)!;
  assert.deepEqual(bar.segs.map((x) => x.state), ["unread", "waiting", "working"]);
  assert.equal(bar.segs[0].to, NOW - HOUR);
  // The read of the rest fills it: the wait shows from its start, and nothing is unread.
  const rest: M.SessionLog = { sessions: [sess("w", NOW - 5 * HOUR)], transitions: [tr("w", NOW - 5 * HOUR, "idle"), tr("w", NOW - 3 * HOUR, "waiting", { cause: "bell" })] };
  pieces = M.addPiece(pieces, { from, to: NOW - HOUR, minMs: 1000, log: rest });
  assert.deepEqual(M.unread(pieces, from, NOW, 1000), []);
  const run2 = lanes({ log: M.joinPieces(pieces)! }).find((l) => l.id === "w")!.runs[0];
  const bar2 = M.barOf(run2, from, NOW, NOW, 400, 4, 0, M.unread(pieces, from, NOW))!;
  assert.deepEqual(bar2.segs.map((x) => x.state), ["idle", "waiting", "working"]);
  assert.equal(bar2.segs[1].from, NOW - 3 * HOUR);
  // An older Host says no covered_from: the start is a row surely in the window.
  const old: M.SessionLog = { ...cutLog, covered_from: undefined };
  assert.equal(M.coveredFrom(old, from, NOW), NOW - 30 * MIN + 1);
  assert.equal(M.coveredFrom({ ...cutLog, truncated: false }, from, NOW), from);
});

test("#308: a coarse read counts as unread for a much finer window; a live state stays until the log holds it", () => {
  const pieces = M.addPiece([], { from: NOW - 10 * HOUR, to: NOW, minMs: 60_000, log: { sessions: [], transitions: [] } });
  assert.deepEqual(M.unread(pieces, NOW - HOUR, NOW, 60_000), []);
  assert.deepEqual(M.unread(pieces, NOW - HOUR, NOW, 1000), [[NOW - HOUR, NOW]]);
  // The view saw a wait a minute ago; skiffd has not written it yet, so a read since lacks it.
  const w = live("w", NOW - 2 * HOUR, { state: "waiting", waiting_cause: "bell" });
  const seen = new Map([[M.runKey("w", w.started_at), [M.livePoint(w, NOW - MIN, false)]]]);
  const log: M.SessionLog = { sessions: [sess("w", w.started_at)], transitions: [tr("w", w.started_at, "working")] };
  const lane = lanes({ log, live: [w], seen }).find((l) => l.id === "w")!;
  assert.equal(M.stateNow(lane)?.state, "waiting");
  assert.equal(M.stateNow(lane)?.at, NOW - MIN);
  // Once a read holds it, the log's time counts and the live point adds nothing.
  const later: M.SessionLog = { ...log, transitions: [...log.transitions, tr("w", NOW - MIN - 3000, "waiting", { cause: "bell" })] };
  const lane2 = lanes({ log: later, live: [w], seen }).find((l) => l.id === "w")!;
  assert.deepEqual(lane2.runs[0].points.map((p) => [p.at, p.state]), [[w.started_at, "working"], [NOW - MIN - 3000, "waiting"]]);
  // A short wait the view saw, which a coarse read merged away, keeps its end.
  const seen3 = new Map([[M.runKey("w", w.started_at), [M.livePoint({ ...w, state: "waiting" }, NOW - 30 * MIN, false), M.livePoint({ ...w, state: "working" }, NOW - 29 * MIN, false)]]]);
  const lane3 = lanes({ log, live: [w], seen: seen3 }).find((l) => l.id === "w")!;
  assert.deepEqual(lane3.runs[0].points.map((p) => p.state), ["working", "waiting", "working"]);
});

test("#308: at the piece limit, a read is never evicted with the window it covers; the window's gaps fill and stop", () => {
  const empty: M.SessionLog = { sessions: [], transitions: [] };
  const H = HOUR;
  // 33 hour-long reads across a 33-hour window, read one at a time, as a zoomed-out Recorder does.
  const w = { start: NOW - 33 * H, end: NOW };
  let pieces: M.Piece[] = [];
  let reads = 0;
  for (; reads < 200; reads++) {
    const gap = M.unread(pieces, w.start, w.end, 1000).pop();
    if (!gap) break;
    const before = M.unreadLen(pieces, w.start, w.end, 1000);
    const piece = { from: Math.max(gap[0], gap[1] - H), to: gap[1], minMs: 1000, log: { ...empty } };
    pieces = M.keepNear(M.addPiece(pieces, piece), w, piece);
    assert.ok(M.unreadLen(pieces, w.start, w.end, 1000) < before, "each read makes progress");
  }
  assert.equal(reads, 33, "33 reads fill it, and then no read is asked");
  assert.ok(pieces.length > M.MAX_PIECES, "the window keeps all it needs");
  // Outside the window, the farthest reads go first; the newest stays.
  const off = M.keepNear([...pieces, { from: NOW - 100 * H, to: NOW - 99 * H, minMs: 1000, log: { ...empty } }], w);
  assert.equal(off.length, pieces.length);
  assert.ok(off.every((p) => p.from >= w.start));
});

test("#308: at a seam between reads, the newer read's state at its start counts there when the older read lacks it", () => {
  // The first read holds [0, 100] with idle at 10; the wait at 90 was written after it.
  const a: M.SessionLog = { sessions: [sess("w", 0)], transitions: [tr("w", 10, "idle")] };
  const b: M.SessionLog = { sessions: [sess("w", 0)], transitions: [tr("w", 90, "waiting", { cause: "bell" }), tr("w", 150, "working")] };
  let pieces = M.addPiece([], { from: 0, to: 100, minMs: 1, log: a });
  pieces = M.addPiece(pieces, { from: 100, to: 200, minMs: 1, log: b });
  const rows = M.joinPieces(pieces)!.transitions.map((t) => [t.at, t.state]);
  assert.deepEqual(rows, [[10, "idle"], [100, "waiting"], [150, "working"]]);
  // When the older read has it, nothing is added.
  const a2: M.SessionLog = { ...a, transitions: [tr("w", 10, "idle"), tr("w", 90, "waiting", { cause: "bell" })] };
  const both = M.addPiece(M.addPiece([], { from: 0, to: 100, minMs: 1, log: a2 }), { from: 100, to: 200, minMs: 1, log: b });
  assert.deepEqual(M.joinPieces(both)!.transitions.map((t) => [t.at, t.state]), [[10, "idle"], [90, "waiting"], [150, "working"]]);
});

test("#308: at a seam, a real row at the boundary wins over the state rebuilt there", () => {
  const a: M.SessionLog = { sessions: [sess("w", 0)], transitions: [tr("w", 10, "idle")] };
  const b: M.SessionLog = { sessions: [sess("w", 0)], transitions: [tr("w", 90, "waiting", { cause: "bell" }), tr("w", 100, "working")] };
  const pieces = M.addPiece(M.addPiece([], { from: 0, to: 100, minMs: 1, log: a }), { from: 100, to: 200, minMs: 1, log: b });
  const log = M.joinPieces(pieces)!;
  assert.deepEqual(log.transitions.map((t) => [t.at, t.state]), [[10, "idle"], [100, "working"]]);
  const run = lanes({ log }).find((l) => l.id === "w")!.runs[0];
  assert.equal(run.points[run.points.length - 1].state, "working");
});

test("#308: a late observation of a wait the log already ended adds no second wait", () => {
  const w = live("w", NOW - 2 * HOUR, { state: "working" });
  const s0 = NOW - 10 * MIN;
  // The log: working, a wait from s0 + 100 s to s0 + 110 s, then working.
  const log: M.SessionLog = {
    sessions: [sess("w", w.started_at)],
    transitions: [tr("w", w.started_at, "working"), tr("w", s0 + 100_000, "waiting", { cause: "bell" }), tr("w", s0 + 110_000, "working")],
  };
  // The view saw working at open, then the wait late at 112 s, then working at 120 s.
  const seen = new Map([[M.runKey("w", w.started_at), [
    M.livePoint(w, s0, false),
    M.livePoint({ ...w, state: "waiting", waiting_cause: "bell" }, s0 + 112_000, false),
    M.livePoint(w, s0 + 120_000, false),
  ]]]);
  const run = lanes({ log, live: [w], seen }).find((l) => l.id === "w")!.runs[0];
  assert.deepEqual(run.points.map((p) => [p.at - s0, p.state]), [[w.started_at - s0, "working"], [100_000, "waiting"], [110_000, "working"]]);
  // A new wait after the read, which the log does not hold yet, still shows.
  const seen2 = new Map([[M.runKey("w", w.started_at), [M.livePoint(w, s0 + 200_000, false), M.livePoint({ ...w, state: "waiting", waiting_cause: "bell" }, s0 + 300_000, false)]]]);
  const run2 = lanes({ log, live: [w], seen: seen2 }).find((l) => l.id === "w")!.runs[0];
  assert.deepEqual(run2.points.slice(-1).map((p) => [p.at - s0, p.state]), [[300_000, "waiting"]]);
});

test("#306: the live shell mark follows skiffd's log: a restored shell that offers to resume its agent is idle", () => {
  const was = { agent: "claude", title: null };
  // Restored: the agent ran before the restore, bash in front, the pane offers to resume. The log has it idle.
  assert.equal(M.shellNow(live("s", NOW, { state: "idle", foreground_program: "bash", was, resume: was })), false);
  // A restored agent_exit is no hand-over either.
  assert.equal(M.shellNow(live("s", NOW, { state: "idle", foreground_program: "bash", was, resume: was, agent_exit: 0 })), false);
  // The agent ran in this session and exited: shell, as the log writes it.
  assert.equal(M.shellNow(live("s", NOW, { state: "idle", foreground_program: "bash", was, resume: null })), true);
  assert.equal(M.shellNow(live("s", NOW, { state: "idle", foreground_program: "bash", was, agent_exit: 0 })), true);
  // The agent in front, or a plain shell that never ran one: no shell mark.
  assert.equal(M.shellNow(live("s", NOW, { state: "idle", foreground_program: "claude", was })), false);
  assert.equal(M.shellNow(live("s", NOW, { state: "idle", foreground_program: "bash" })), false);
});

/** #308: a lane from the log's rows and what the view saw, as [s from s0, state]. */
function liveRun(rows: [number, string][], seenAt: [number, string][]) {
  const s0 = NOW - 10 * MIN;
  const w = live("w", s0, { state: "working" });
  const log: M.SessionLog = { sessions: [sess("w", s0)], transitions: rows.map(([at, st]) => tr("w", s0 + at * 1000, st, st === "waiting" ? { cause: "bell" } : {})) };
  const pt = (at: number, st: string) => M.livePoint({ ...w, state: st, waiting_cause: st === "waiting" ? "bell" : null }, s0 + at * 1000, false);
  const seen = new Map([[M.runKey("w", s0), seenAt.map(([at, st]) => pt(at, st))]]);
  const run = lanes({ log, live: [w], seen }).find((l) => l.id === "w")!.runs[0];
  return run.points.map((p) => [(p.at - s0) / 1000, p.state]);
}

test("#308: an old wait the log already ended does not hide a new wait the view saw", () => {
  // The log: working, a wait from 10 s to 20 s, working. The view saw working at 1 s, then a new wait at 100 s.
  assert.deepEqual(liveRun([[0, "working"], [10, "waiting"], [20, "working"]], [[1, "working"], [100, "waiting"]]),
    [[0, "working"], [10, "waiting"], [20, "working"], [100, "waiting"]]);
});

test("#308: a Recorder that opens on a late look at a wait the log ended draws no second wait", () => {
  // The log: a wait from 10 s, working from 20 s. The view first saw the wait at 22 s, then working at 25 s.
  assert.deepEqual(liveRun([[0, "working"], [10, "waiting"], [20, "working"]], [[22, "waiting"], [25, "working"]]),
    [[0, "working"], [10, "waiting"], [20, "working"]]);
  // The earlier case: the log's wait from 100 s to 110 s, seen late at 112 s, then working at 120 s.
  assert.deepEqual(liveRun([[0, "working"], [100, "waiting"], [110, "working"]], [[1, "working"], [112, "waiting"], [120, "working"]]),
    [[0, "working"], [100, "waiting"], [110, "working"]]);
});

test("#308: the latest state the view saw stands when the log's last state differs, even near an old wait", () => {
  // The log: working, a wait from 10 s to 20 s, working. The view saw working at 1 s and a new wait at 23 s; it still waits.
  assert.deepEqual(liveRun([[1, "working"], [10, "waiting"], [20, "working"]], [[1, "working"], [23, "waiting"]]),
    [[1, "working"], [10, "waiting"], [20, "working"], [23, "waiting"]]);
});

// ---- Task history (#322): a bracket's stretches ----

test("history: a task sent, blocked for an hour, sent on and done draws four stretches at those times", () => {
  const w = live("w1", NOW - 5 * HOUR);
  const ls = lanes({ live: [...skippers(), w] });
  const t0 = NOW - 4 * HOUR;
  const changes = [{ at: t0, state: "sent" }, { at: t0 + HOUR, state: "blocked" }, { at: t0 + 2 * HOUR, state: "sent" }, { at: t0 + 3 * HOUR, state: "done" }];
  const tk = task("a", { pane_id: "w1", pane_gen: w.started_at, sent: t0, end: t0 + 3 * HOUR, changes, changesFrom: NOW - 24 * HOUR });
  const [m] = M.placeTasks(ls, [tk]);
  assert.deepEqual(m.stretches, [
    { from: t0, to: t0 + HOUR, state: "sent" },
    { from: t0 + HOUR, to: t0 + 2 * HOUR, state: "blocked" },
    { from: t0 + 2 * HOUR, to: t0 + 3 * HOUR, state: "sent" },
    { from: t0 + 3 * HOUR, to: t0 + 3 * HOUR, state: "done" },
  ]);
  // An open task: its last stretch ends at now.
  const [open] = M.placeTasks(ls, [{ ...tk, end: null, changes: changes.slice(0, 2) }]);
  assert.deepEqual(open.stretches, [{ from: t0, to: t0 + HOUR, state: "sent" }, { from: t0 + HOUR, to: null, state: "blocked" }]);
  // Not sent, then sent: the first stretch is the dotted one.
  const [late] = M.placeTasks(ls, [{ ...tk, end: null, changes: [{ at: t0, state: "pending" }, { at: t0 + HOUR, state: "sent" }] }]);
  assert.deepEqual(late.stretches.map((s) => s.state), ["pending", "sent"]);
});

test("history: no changes, a send before changes_from, an older Host and an unknown state each draw the one plain bracket", () => {
  const w = live("w1", NOW - 5 * HOUR);
  const ls = lanes({ live: [...skippers(), w] });
  const t0 = NOW - 4 * HOUR;
  const changes = [{ at: t0, state: "sent" }, { at: t0 + HOUR, state: "done" }];
  const tk = task("a", { pane_id: "w1", pane_gen: w.started_at, sent: t0, end: t0 + HOUR });
  const plain = (extra: Partial<M.TaskIn>) => M.placeTasks(ls, [{ ...tk, ...extra }])[0];
  const today = M.placeTasks(ls, [tk])[0];
  assert.deepEqual(today.stretches, [], "an older Host, or an older app's row: no changes and no changes_from");
  assert.deepEqual(plain({ changes: [], changesFrom: NOW - 24 * HOUR }).stretches, []);
  assert.deepEqual(plain({ changes }).stretches, [], "changes with no changes_from");
  // The log was reset after the send: the task from before it is plain, a new one has stretches.
  assert.deepEqual(plain({ changes: [{ at: t0 + HOUR, state: "done" }], changesFrom: t0 + 1 }).stretches, []);
  assert.equal(plain({ changes, changesFrom: t0 }).stretches.length, 2);
  assert.deepEqual(plain({ changes: [{ at: t0, state: "sent" }, { at: t0 + HOUR, state: "parked" }], changesFrom: t0 }).stretches, []);
  // The plain bracket is the bracket of today in every other field.
  assert.deepEqual({ ...plain({ changes, changesFrom: t0 }), stretches: [] }, today);
});

test("history: after a ledger change, the read for the tasks' history takes the newest read again, on to now", () => {
  const log: M.SessionLog = { sessions: [], transitions: [], truncated: false };
  const old = { from: NOW - 5 * HOUR, to: NOW - HOUR, minMs: 1000, log };
  const tail = { from: NOW - HOUR, to: NOW - MIN, minMs: 1000, log };
  assert.equal(M.historyRead([], NOW, 1000), null);
  // The newest read is replaced: the count of pieces stays.
  assert.deepEqual(M.historyRead([old, tail], NOW, 1000), [NOW - HOUR, NOW]);
  assert.equal(M.addPiece([old, tail], { from: NOW - HOUR, to: NOW, minMs: 1000, log }).length, 2);
  // A long newest read, or a coarse one, stays: the read starts at its end.
  assert.deepEqual(M.historyRead([old], NOW - 30 * MIN, 1000), [NOW - HOUR, NOW - 30 * MIN]);
  assert.deepEqual(M.historyRead([old, { ...tail, minMs: 60_000 }], NOW, 1000), [NOW - MIN, NOW]);
});

test("Recorder keeps each Host's face when selection changes and lanes redraw", () => {
  class Element {
    children: Element[] = [];
    dataset: Record<string, string> = {};
    style = { setProperty() {} };
    classList = { add() {}, toggle() {} };
    clientWidth = 1000;
    clientHeight = 800;
    scrollTop = 0;
    value = "";
    cls: string;
    textContent: string;
    constructor(cls = "", textContent = "") { this.cls = cls; this.textContent = textContent; }
    append(...children: Element[]) { this.children.push(...children); for (const child of children) child.parent = this; }
    replaceChildren(...children: Element[]) { this.children = children; }
    setAttribute() {}
    removeAttribute() {}
    parent?: Element;
    remove() { if (this.parent) this.parent.children = this.parent.children.filter((child) => child !== this); }
    hasAttribute() { return false; }
    addEventListener() {}
    findAll(cls: string): Element[] {
      return [...(this.cls === cls ? [this] : []), ...this.children.flatMap((child) => child.findAll(cls))];
    }
  }

  let bound = "0";
  const sessions = new Map([["same", live("same", Date.now() - MIN, { skipper: "web" })]]);
  const hosts = ["0", "1"].map((key) => ({
    key, up: true, gen: 1, head: () => [], log: () => null,
    within<T>(fn: () => T): T {
      const previous = bound;
      bound = key;
      try { return fn(); } finally { bound = previous; }
    },
  }));
  const { createRecorder } = moduleFromSource("../src/workspace/missionControl/recorder.ts", {
    "./recorderModel": M,
    "../../appearance/agentIcon": { agentKind: () => "claude", agentProgram: () => true },
    "../../app/state": { S: { projects: [] }, sessions },
    "../../app/skiffAgent": { skiffAgentName: () => "Admiral" },
    "../../ui/dom": {
      h: (_tag: string, cls?: string, text?: string) => new Element(cls, text),
      setAttr() {},
      setText() {},
    },
    "../../ui/motion": { still: () => true },
    "../../i18n": { t: (key: string) => key, tn: (key: string) => key },
    "../../i18n/time": { zoneOffset: () => 0, shortDate: () => "", axisTime: () => "", clockTime: () => "", dateTime: () => "" },
    "../ledgerStore": { ledgerRows: () => [], generation: 0 },
    "../model": { locate: () => null },
    "../skippersView": { skipperStateWord: () => null },
    "../skipperFace": {
      faceSig: (scope: string) => [bound, scope],
      skipperFace: (scope: string) => new Element("face", `${bound}:${scope}`),
    },
    "../tree": { treeSections: () => [{ projects: [{ name: "web" }] }] },
  }, { document: { createElement: () => ({ getContext: () => null }) }, requestAnimationFrame: () => 1, localStorage: { getItem: () => null } }, "");
  const parent = new Element();
  const recorder = createRecorder({ parent, search: new Element(), appZoom: () => 1, hosts: () => hosts, focusBoard() {} });
  recorder.show(null);
  const faces = () => parent.findAll("face").map((face) => face.textContent);
  const initial = faces();
  for (const selected of ["1", "0"]) {
    bound = selected;
    // Invalidate the headers as a live session update would.
    sessions.get("same").title = selected;
    recorder.draw();
    assert.deepEqual(faces(), initial);
    assert.equal(bound, selected);
  }
  assert.deepEqual(initial, ["0:web", "1:web"]);
});

test("quiet lanes: a lane with no working, waiting or task in the window hides; a busy lane and a head with a busy worker stay", () => {
  const log: M.SessionLog = {
    sessions: [
      sess("skweb", NOW - 5 * HOUR, { actor: "skipper:web" }),
      sess("skapi", NOW - 5 * HOUR, { actor: "skipper:api", cwd: "/src/api" }),
      sess("idle", NOW - 4 * HOUR),
      sess("old", NOW - 4 * HOUR),
      sess("now", NOW - 4 * HOUR),
      sess("tasked", NOW - 4 * HOUR, { cwd: "/src/api", project: "api" }),
    ],
    transitions: [
      tr("skweb", NOW - 5 * HOUR, "idle"), tr("skapi", NOW - 5 * HOUR, "idle"),
      tr("idle", NOW - 4 * HOUR, "idle"),
      tr("old", NOW - 4 * HOUR, "working"), tr("old", NOW - 30 * MIN, "idle"),
      tr("now", NOW - 4 * HOUR, "idle"),
      tr("tasked", NOW - 4 * HOUR, "idle"),
    ],
  };
  const ls = lanes({ log, live: [
    live("skweb", NOW - 5 * HOUR, { skipper: "web", state: "idle" }), live("skapi", NOW - 5 * HOUR, { skipper: "api", state: "idle", cwd: "/src/api" }),
    live("idle", NOW - 4 * HOUR, { state: "idle" }), live("old", NOW - 4 * HOUR, { state: "idle" }), live("now", NOW - 4 * HOUR, { state: "waiting" }),
    live("tasked", NOW - 4 * HOUR, { state: "idle", cwd: "/src/api" }),
  ] });
  const w = (id: string) => `w:${id}@${NOW - 4 * HOUR}`;
  const set = M.laneSet(ls, NOW - 15 * MIN, NOW, NOW);
  // The task on `tasked` is open: it ends at now.
  const marks: M.MarkSpan[] = [{ lane: w("tasked"), from: "scope:api", start: NOW - 2 * HOUR, end: null }];
  const quiet = M.quietLanes(ls, set, marks, NOW - 15 * MIN, NOW, NOW);
  // `idle` is idle all through; `old` worked before the window; the web head is quiet, but its worker `now` waits now.
  assert.deepEqual([...quiet].sort(), [w("idle"), w("old")].sort());
  // An hour back, `old` worked: it shows. The task still holds `tasked` and its api head.
  const back = M.quietLanes(ls, M.laneSet(ls, NOW - 2 * HOUR, NOW - HOUR, NOW), marks, NOW - 2 * HOUR, NOW - HOUR, NOW);
  assert.deepEqual([...back].sort(), [w("idle")]);
  // With no task, the api head and its worker are both quiet: the head goes too.
  assert.deepEqual([...M.quietLanes(ls, set, [], NOW - 15 * MIN, NOW, NOW)].sort(), ["scope:api", w("idle"), w("old"), w("tasked")].sort());
  // A send tick from a head in the window is activity of the head.
  const sent = M.quietLanes(ls, set, [{ lane: w("idle"), from: "scope:api", start: NOW - 5 * MIN, end: NOW - 4 * MIN }], NOW - 15 * MIN, NOW, NOW);
  assert.ok(!sent.has("scope:api") && !sent.has(w("idle")));
});
