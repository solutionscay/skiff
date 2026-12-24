// Mission control's graph: the layout, the connectors, the arrows' moves and the key map.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as G from "../src/workspace/missionLayout.ts";
import * as Grid from "../src/workspace/missionControl/grid.ts";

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

function corners(d: string): { x: number; y: number }[] {
  const n = [...d.matchAll(/([MLQ])([\d.\- ]+)/g)];
  return n.map((m) => { const v = m[2].trim().split(" ").map(Number); return { x: v[0], y: v[1] }; });
}
const through = (a: { x: number; y: number }, b: { x: number; y: number }, r: G.Rect) =>
  Math.max(a.x, b.x) > r.x + 1 && Math.min(a.x, b.x) < r.x + r.w - 1 && Math.max(a.y, b.y) > r.y + 1 && Math.min(a.y, b.y) < r.y + r.h - 1;

test("no connector crosses an agent or a Skipper's lines that it does not tie, in one line and in more", () => {
  const g: G.Graph = {
    admiral: "ad",
    fleets: [
      { key: "fleet:Skiff", name: "Skiff", skipper: null, projects: [project("skiff", ["a1", "a2", "a3"], { skipper: "sk-skiff" }), project("web", ["b1", "b2"], { skipper: "sk-web" })] },
      { key: "fleet:Cay", name: "Cay", skipper: "sk-cay", projects: [project("vault", ["c1"], { skipper: "sk-vault" }), project("tool", ["c4"])] },
    ],
    projects: [project("hsd", ["e1"], { skipper: "sk-hsd" }), project("other", ["o1", "o2"])],
  };
  for (const w of [2400, 1100, 700]) {
    const p = board(g, w);
    let n = 0;
    const bad: string[] = [];
    for (const from of p.faces.keys()) for (const to of p.cards.keys()) {
      const own = p.at.get(to);
      // Admiral reaches all; a Skipper its own agents; a fleet Skipper its fleet.
      if (to === "ad" || to === from || !(from === "ad" || own?.rail?.owner === from || own?.owner === from)) continue;
      const pts = corners(Grid.route(p, from, to)!);
      n++;
      for (const [id, r] of p.cards) {
        if (id === from || id === to) continue;
        // Over the text of a Skipper, not over the clear space beside its face.
        const f = p.faces.get(id);
        const box = f ? { x: f.x, y: f.y + f.h, w: r.w - 24, h: r.y + r.h - f.y - f.h } : r;
        for (let i = 1; i < pts.length; i++) if (through(pts[i - 1], pts[i], box)) bad.push(`${from} > ${to} crosses ${id} at ${w}`);
      }
    }
    assert.deepEqual(bad, []);
    assert.ok(n > 15);
  }
});

test("the Hosts stand one under the other and share the height", () => {
  assert.deepEqual(G.shareHeight([{ open: 500, least: 300 }, { open: 500, least: 300 }], 700), [400, 300]);
  assert.deepEqual(G.shareHeight([{ open: 500, least: 300 }, { open: 500, least: 300 }], 1200), [500, 700]);
  const [a, b] = G.hostFrameLayout([{ w: 900, h: 400 }, { w: 900, h: 300 }]);
  assert.equal(b.box.y - a.box.y - a.box.h, G.HOST_GAP);
});
