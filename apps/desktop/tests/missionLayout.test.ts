// Mission control's graph: the layout, the connectors, the arrows' moves and the key map.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as G from "../src/workspace/missionLayout.ts";
import * as Grid from "../src/workspace/missionControl/grid.ts";
import { CLOSE } from "../src/workspace/missionControl/lanes.ts";

const project = (name: string, cards: string[], extra: Partial<G.GProject> = {}): G.GProject => ({ key: `project:${name}`, name, skipper: null, cards, plans: [], ...extra });

/** Admiral, a fleet with its Skipper and two projects, a project with its Skipper, a plain project, Other. */
function graph(): G.Graph {
  return {
    admiral: "ad",
    fleets: [{ key: "fleet:Web", name: "Web", skipper: "sk-web", projects: [project("storefront", ["s1", "s2", "s3"], { plans: [{ uid: "p1", title: "Release", cards: ["s1", "s3"], done: 1 }] }), project("checkout", ["s4", "s5"])] }],
    projects: [project("skiff", ["s6", "s7", "s8"], { skipper: "sk-skiff" }), project("gesher", ["s9", "s10"]), project("other", ["s11"])],
  };
}

const overlap = (a: G.Rect, b: G.Rect) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const inside = (a: G.Rect, b: G.Rect) => a.x >= b.x && a.y >= b.y && a.x + a.w <= b.x + b.w && a.y + a.h <= b.y + b.h;

/** The board at `w` × `h`: text 60 px, an open agent 90 px, and the kinds by the first letter of the id: q quiet, n needs you, else working. */
const sizes: Grid.Sizes = { text: () => 60, card: () => 90, line: (id) => id[0] === "q", folds: (id) => id[0] !== "q" && id[0] !== "n", strip: 44, admiral: 200 };
const board = (g: G.Graph, w = 1400, h = 900) => Grid.layoutGraph(Grid.planGraph(g, w), sizes, h);

test("the picture keeps cards apart, in their columns, under their Skippers", () => {
  const g = graph();
  const p = board(g);
  const cards = [...p.cards.entries()];
  assert.equal(p.cards.size, 14, "every session, Skipper and Admiral has a card");
  for (const [a, ra] of cards) for (const [b, rb] of cards) if (a < b) assert.ok(!overlap(ra, rb), `${a} and ${b} overlap`);
  for (const pr of [...g.fleets[0].projects, ...g.projects]) for (const id of pr.cards) assert.ok(inside(p.cards.get(id)!, p.clusters.get(pr.key)!), `${id} inside ${pr.key}`);
  for (const key of ["project:storefront", "project:checkout"]) assert.ok(inside(p.clusters.get(key)!, p.clusters.get("fleet:Web")!), `${key} on the fleet's ground`);
  for (const [id, r] of p.cards) if (id !== "ad") assert.ok(r.y > p.faces.get("ad")!.y + p.faces.get("ad")!.h, `${id} under Admiral`);
  assert.ok(p.cards.get("sk-skiff")!.y + p.cards.get("sk-skiff")!.h <= p.cards.get("s6")!.y);
  assert.ok(p.cards.get("s6")!.x > p.at.get("s6")!.rail!.x, "the work hangs right of the rail");
  const plan = p.plans.find((pl) => pl.plan.uid === "p1")!;
  assert.ok(plan.y + plan.h <= p.cards.get("s1")!.y);
  // Every column stands on a ground: no name hangs alone.
  for (const c of p.clusters.values()) assert.ok(p.grounds.some((gr) => inside(c, gr)));
});

test("what gives way: working agents fold, then the board scrolls; needs you never folds; projects with nothing are one strip", () => {
  const g: G.Graph = { admiral: "ad", fleets: [], projects: [project("a", ["n1", "w1", "w2", "q1"], { skipper: "sk" }), project("b", ["w3"]), project("none", []), project("none2", [])] };
  const tall = board(g, 1400, 1200);
  assert.deepEqual([...tall.folded], ["q1"], "with room, only what is idle or done is one line");
  const low = board(g, 1400, 480);
  assert.ok(low.folded.has("w1") && low.folded.has("w2") && !low.folded.has("n1"));
  assert.ok(board(g, 1400, 200).h > 200, "no room left: it scrolls");
  assert.ok(!board(g, 1400, 200).folded.has("n1"));
  assert.ok(low.strip && !low.clusters.has("project:none"));
  // Too narrow for one line: the fleet keeps the first, the projects in no fleet stand under it.
  const narrow = Grid.planGraph(graph(), 1000);
  assert.deepEqual(narrow.lines.map((l) => l.map((gr) => gr.fleet)), [["fleet:Web"], [null]]);
  for (const w of [500, 1000, 1400, 2560]) for (const l of Grid.planGraph(graph(), w).lines) for (const gr of l) assert.ok(gr.x + gr.w <= w + 0.5, `inside ${w}`);
});

test("the arrows light the nearest card on the board; a column is never lit", () => {
  const { cards, clusters } = board(graph());
  const mid = (id: string) => ({ x: cards.get(id)!.x + cards.get(id)!.w / 2, y: cards.get(id)!.y + cards.get(id)!.h / 2 });
  const go = (id: string, dir: G.Dir, at = mid(id)) => G.navMove(cards, id, dir, at);
  assert.equal(go("s1", "down"), "s3", "the next card on screen, in its plan's order");
  assert.equal(go("s3", "down"), "s2");
  assert.equal(go("sk-skiff", "down"), "s6", "a Skipper's Down is its first card");
  assert.equal(go("s6", "up"), "sk-skiff");
  assert.equal(go("sk-web", "right"), "s1", "the column beside it");
  assert.equal(go("s4", "left"), "s1", "the card beside it");
  assert.equal(go("s2", "down"), null, "at an edge the light stays");
  for (const id of cards.keys()) for (const dir of ["up", "down", "left", "right"] as G.Dir[]) {
    const to = go(id, dir);
    assert.ok(to === null || cards.has(to), `${id} ${dir} -> ${to}`);
  }
  assert.equal(G.navNearest(cards, clusters.get("project:storefront")!, clusters.get("project:storefront")!), "s1");
});

test("the key map: plain keys on the board, the caret's keys in the search, action keys everywhere", () => {
  const none = { ctrl: false, shift: false, alt: false, meta: false };
  const on = (key: string, action: string | null = null, inSearch = false, text = false) => G.boardCommand(key, action, inSearch, text, none);
  assert.equal(on("ArrowDown"), "down");
  assert.equal(on("ArrowUp"), "up");
  assert.equal(on("ArrowRight"), "right");
  assert.equal(on("ArrowLeft"), "left");
  assert.equal(on("Enter"), "go");
  // The Recorder's keys: Shift+Enter, Page Up, Page Down and End. Space is not the board's key: nothing folds.
  assert.equal(G.boardCommand("Enter", null, false, false, { ...none, shift: true }), "go-alt");
  assert.deepEqual([" ", "PageUp", "PageDown", "End"].map((k) => on(k)), [null, "page-back", "page-fwd", "end"]);
  assert.equal(on("Home"), "fit");
  assert.equal(on("="), "zoom-in");
  assert.equal(on("-"), "zoom-out");
  assert.equal(on("Escape"), "close");
  assert.equal(on("Escape", null, false, true), "clear-search", "the first Esc clears the search");
  assert.equal(on("Escape", null, true, true), "clear-search");
  // In the search, Left, Right, Space and Home move the caret; Up and Down still move on the board.
  for (const k of ["ArrowLeft", "ArrowRight", " ", "Home", "End", "PageUp", "-"]) assert.equal(on(k, null, true), null, k);
  assert.equal(on("ArrowDown", null, true), "down");
  assert.equal(on("Enter", null, true), "go");
  // The action keys keep their meaning in both places.
  const acts: [string, G.BoardCommand][] = [["palette", "search"], ["mission-control", "close"], ["maximize", "go-max"], ["focus-mode", "view"], ["next-waiting", "next-waiting"], ["ledger", "panel"], ["project-menu", "menu"], ["settings", "settings"], ["skiff-agent", "skipper"], ["session-next", "down"], ["session-prev", "up"], ["list-project", "left"], ["list-back", "right"]];
  for (const [a, cmd] of acts) {
    assert.equal(on("x", a), cmd, a);
    assert.equal(on("x", a, true), cmd, `${a} in the search`);
  }
  // A key with a modifier that is no action is not the board's.
  assert.equal(G.boardCommand("ArrowDown", null, false, false, { ...none, ctrl: true }), null);
  assert.equal(on("a"), null);
});

test("type to search: a typed character goes into the search; the board's keys keep their meaning; Esc clears and goes back to the board", () => {
  const none = { ctrl: false, shift: false, alt: false, meta: false };
  const types = (key: string, mods = none) => G.boardCommand(key, null, false, false, mods) === null && G.typesIntoSearch(key, mods);
  // Letters, capitals, digits and punctuation type, on Crew and the Recorder alike.
  for (const k of ["a", "Z", "7", "é", "/", "?", "."]) assert.equal(types(k, k === "Z" || k === "?" ? { ...none, shift: true } : none), true, k);
  // The board's own keys keep their meaning: arrows, Enter, Shift+Enter, =, +, -, Home, End, Page Up and Down, Esc.
  const own: [string, Partial<typeof none>, G.BoardCommand][] = [["ArrowUp", {}, "up"], ["ArrowDown", {}, "down"], ["ArrowLeft", {}, "left"], ["ArrowRight", {}, "right"], ["Enter", {}, "go"], ["Enter", { shift: true }, "go-alt"], ["=", {}, "zoom-in"], ["+", { shift: true }, "zoom-in"], ["-", {}, "zoom-out"], ["Home", {}, "fit"], ["End", {}, "end"], ["PageUp", {}, "page-back"], ["Escape", {}, "close"]];
  for (const [k, m, cmd] of own) {
    assert.equal(G.boardCommand(k, null, false, false, { ...none, ...m }), cmd, k);
    assert.equal(G.typesIntoSearch(k, { ...none, ...m }), false, `${k} does not type into the search`);
  }
  // Space, keys that name no character, and Ctrl, Alt or ⌘ chords stay out of the search.
  for (const k of [" ", "Tab", "Backspace", "F1", "Shift", "Dead"]) assert.equal(G.typesIntoSearch(k, none), false, k);
  for (const m of [{ ctrl: true }, { alt: true }, { meta: true }]) assert.equal(G.typesIntoSearch("a", { ...none, ...m }), false);
  // An action key keeps its meaning before any typing.
  assert.equal(G.boardCommand("p", "palette", false, false, { ...none, ctrl: true, shift: true }), "search");
  // In the search, = and - type; Esc clears it, with text or without, and does not close the board.
  assert.equal(G.boardCommand("-", null, true, true, none), null);
  assert.equal(G.boardCommand("+", null, true, true, { ...none, shift: true }), null);
  assert.equal(G.boardCommand("Escape", null, true, false, none), "clear-search");
  assert.equal(G.boardCommand("Escape", null, true, true, none), "clear-search");
});

test("the view: in its limits, zoom at a point, reveal, the edge tick", () => {
  assert.deepEqual(G.clampView({ x: 50, y: 50, z: 1 }, 400, 300, 800, 600), { x: 200, y: 0, z: 1 }, "a small board stands at the top, in the middle");
  assert.deepEqual(G.clampView({ x: -900, y: -900, z: 1 }, 1000, 1000, 800, 600), { x: -200, y: -400, z: 1 });
  const z = G.zoomView({ x: 0, y: 0, z: 1 }, 2, 100, 100);
  assert.deepEqual(z, { x: -100, y: -100, z: 2 });
  assert.equal(G.zoomView(z, 9, 0, 0).z, G.ZOOM_MAX);
  const r = { x: 10, y: 700, w: 100, h: 50 };
  assert.deepEqual(G.edgeTick({ x: 0, y: 0, z: 1 }, r, 800, 600), { x: 55, y: 590 });
  const v = G.reveal({ x: 0, y: 0, z: 1 }, { ...r, x: 100 }, 800, 600);
  assert.deepEqual(v, { x: 0, y: -166, z: 1 });
  assert.equal(G.edgeTick(v, r, 800, 600), null);
});

type Seg = { net: string; key: string; x1: number; y1: number; x2: number; y2: number };
/** The straight pieces of each connector, its corners not rounded. */
function segments(p: G.Placed, ties: [string, string][]): Seg[] {
  const out: Seg[] = [];
  for (const [from, to] of ties) {
    const d = Grid.route(p, from, to);
    assert.ok(d, `${from} > ${to} has a line`);
    const n = [...d.matchAll(/([MLQ])([\d.\- ]+)/g)].map((m) => ({ c: m[1], v: m[2].trim().split(" ").map(Number) }));
    // The points of the path: its start, each corner's control point, its end.
    const pts = n.filter((m, i) => m.c !== "L" || i === n.length - 1).map((m) => m.v);
    for (let i = 1; i < pts.length; i++) out.push({ net: from, key: `${from} > ${to}`, x1: Math.min(pts[i - 1][0], pts[i][0]), y1: Math.min(pts[i - 1][1], pts[i][1]), x2: Math.max(pts[i - 1][0], pts[i][0]), y2: Math.max(pts[i - 1][1], pts[i][1]) });
  }
  return out;
}
/** Where a line crosses a card, a face, a name or the strip, or runs closer than `CLOSE` beside another parent's line. */
function faults(p: G.Placed, g: G.Graph, ties: [string, string][]): string[] {
  const boxes: [string, G.Rect][] = [];
  for (const [id, r] of p.cards) {
    const f = p.faces.get(id);
    boxes.push([id, f && id !== g.admiral ? { x: r.x, y: f.y, w: r.w, h: r.y + r.h - f.y } : r]);
  }
  for (const pr of [...g.projects, ...g.fleets.flatMap((f) => f.projects)]) {
    const c = p.clusters.get(pr.key);
    if (c && !pr.skipper) boxes.push([pr.key, { x: c.x + 14, y: c.y + p.name - p.face - 8, w: c.w - 24, h: p.face + 68 }]);
  }
  for (const gr of p.grounds) if (gr.label) boxes.push([`${gr.fleet} name`, { x: gr.x + p.face / 2 + 30, y: gr.y + 6, w: 34 + 8 * gr.fleet!.slice(6).length, h: 18 }]);
  if (p.strip) boxes.push(["strip", { x: p.strip.x + 5, y: p.strip.y, w: p.strip.w - 5, h: p.strip.h }]);
  const list = segments(p, ties);
  const bad = new Set<string>();
  for (const s of list) {
    if (s.x1 < 0 || s.x2 > p.w || s.y1 < 0) bad.add(`${s.key} leaves the board`);
    for (const [id, r] of boxes) if (!s.key.split(" > ").includes(id) && s.x2 > r.x && s.x1 < r.x + r.w && s.y2 > r.y && s.y1 < r.y + r.h) bad.add(`${s.key} crosses ${id}`);
    for (const o of list) {
      if (o.net === s.net) continue;
      const near = (a1: number, a2: number, b1: number, b2: number) => Math.max(a1, b1) - Math.min(a2, b2);
      const flat = s.y1 === s.y2 && o.y1 === o.y2 && near(s.x1, s.x2, o.x1, o.x2) < 0 && Math.abs(s.y1 - o.y1) < CLOSE;
      const tall = s.x1 === s.x2 && o.x1 === o.x2 && near(s.y1, s.y2, o.y1, o.y2) < 0 && Math.abs(s.x1 - o.x1) < CLOSE;
      if (flat || tall) bad.add(`${s.key} runs beside ${o.key}`);
    }
  }
  return [...bad];
}

test("the connectors keep to the lanes: none crosses a card, a face or a name, and two of different parents keep their distance", () => {
  const g: G.Graph = {
    admiral: "ad",
    fleets: [
      { key: "fleet:Cay", name: "Cay", skipper: null, projects: [project("vault", ["qa1", "qa2", "qa3"], { skipper: "sk-vault" })] },
      { key: "fleet:Web", name: "Web", skipper: null, projects: [project("site", ["qb1"]), project("deals", ["qc1"]), project("skiff-web", ["qd1"])] },
      { key: "fleet:Sage", name: "Sage", skipper: "sk-sage", projects: [project("tool", ["qe1"], { skipper: "sk-tool" })] },
    ],
    projects: [project("halo", [], { skipper: "sk-halo" }), project("skiff", ["qf1", "qf2"], { skipper: "sk-skiff" }), project("forms", ["qg1"]), project("other", ["qh1"]), project("quiet", [])],
  };
  const five: [string, string][] = [["ad", "sk-skiff"], ["sk-skiff", "qd1"], ["sk-halo", "qg1"], ["sk-vault", "qh1"], ["sk-tool", "qf2"]];
  for (const w of [2400, 1920, 1000, 700]) for (const n of [1, 2, 5]) {
    const ledger = five.slice(0, n);
    const plan = Grid.planGraph(g, w, ledger);
    const p = Grid.layoutGraph(plan, sizes, 700);
    if (w === 1920) assert.equal(plan.lines.length, 2);
    const own = [...p.at].flatMap(([id, a]): [string, string][] => (a.rail ? [[a.rail.owner, id]] : []));
    assert.deepEqual(faults(p, g, [...plan.ties, ...own]), [], `${n} lines at ${w}`);
  }
  // Two tasks that start do not move the board.
  const at = (n: number) => Grid.layoutGraph(Grid.planGraph(g, 1920, five.slice(0, n)), sizes, 700).cards;
  assert.deepEqual(at(2), at(0));
});

test("the Hosts stand one under the other and share the height", () => {
  assert.deepEqual(G.shareHeight([{ open: 500, least: 300 }, { open: 500, least: 300 }], 700), [400, 300]);
  assert.deepEqual(G.shareHeight([{ open: 500, least: 300 }, { open: 500, least: 300 }], 1200), [500, 700]);
  const [a, b] = G.hostFrameLayout([{ w: 900, h: 400 }, { w: 900, h: 300 }]);
  assert.equal(b.box.y - a.box.y - a.box.h, G.HOST_GAP);
});
