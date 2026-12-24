/**
 * The Crew view's drawing: the grounds, the columns, the faces' lines, the
 * agents' terminals and the connectors, each keyed so what stays stays.
 *
 * A draw has two steps. `prepare` fills the elements and measures them at the
 * widths of the plan (grid.ts). `place` puts them in the height the board
 * gives this Host. A measured height is kept until its text or width changes.
 */
import type { SessionInfo } from "../../platform/types";
import { stateLabel } from "../programStatus";
import { accent, place as placeOf } from "../../app/stateQueries";
import { h } from "../../ui/dom";
import * as G from "../missionLayout";
import { scopeName } from "../model";
import { faceSig } from "../skipperFace";
import { numberedSkippers } from "../skipperOrder";
import { projectBadge } from "../tree";
import { t, tn } from "../../i18n";
import type { createFaces } from "./faces";
import { type Column, heights, layoutGraph, type Plan, planGraph, route, type Sizes, tileBox } from "./grid";
import { createConnectors, type Link } from "./connectors";
import { cardParts, faceParts, failed, kindOf } from "./state";
import type { BoardState } from "../missionControl";

/** Markup to compare, less the busy icon's phase, which is new on each call. */
const strip = (html: string) => html.replace(/--(water|skiff|blink|face-turn)-delay:[^;"]*;?\s*/g, "");

/** Puts `parts` in `el` when they differ from what is there. The element stays, so its light does not flicker. */
export function refill(el: HTMLElement, parts: HTMLElement[]) {
  const next = parts.map((p) => strip(p.outerHTML)).join("");
  if (el.dataset.html === next) return;
  el.dataset.html = next;
  el.replaceChildren(...parts);
}

export function createRenderer(missionState: BoardState, dom: { items: HTMLElement; strings: SVGSVGElement }, hooks: {
  model: () => BoardState["m"];
  isDone: (s: SessionInfo) => boolean; dimmed: (s: SessionInfo) => boolean; cardName: (s: SessionInfo) => string;
  lookOf: (id: string) => 1 | -1; key: (id: string) => string; faces: ReturnType<typeof createFaces>; numberOffset: () => number;
}) {
  const { items, strings } = dom;
  const drawConnectors = createConnectors(strings);
  const { model, isDone, cardName, lookOf, faces } = hooks;
  const grounds = new Map<string, HTMLElement>();
  let plan: Plan | null = null;
  let sizes: Sizes | null = null;
  const stripEl = h("div", "mission-strip");
  /** Each measured height, with the text and the width it was measured at. */
  const measured = new Map<string, { sig: string; h: number }>();

  /** An exited session dims, and so does what the search leaves out. A failure stays in its color. */
  const dimmed = (s: SessionInfo) => (failed(s) ? !!missionState.m.found && !missionState.m.found.has(s.id) : hooks.dimmed(s));

  function setClass(el: HTMLElement, cls: string, on: boolean) {
    el.classList.toggle(cls, on);
  }
  const at = (el: HTMLElement, r: G.Rect) => Object.assign(el.style, { left: `${r.x}px`, top: `${r.y}px`, width: `${r.w}px`, height: `${r.h}px` });

  /** The elements of `map` that `keep` does not have go. */
  function sweep(map: Map<string, HTMLElement>, keep: { has(k: string): boolean }) {
    for (const [k, el] of map) {
      if (keep.has(k)) continue;
      el.remove();
      map.delete(k);
      measured.delete(k);
    }
  }
  function element(map: Map<string, HTMLElement>, key: string, cls: string): HTMLElement {
    let el = map.get(key);
    if (!el) {
      el = h("div", cls);
      el.dataset.id = hooks.key(key);
      map.set(key, el);
      items.appendChild(el);
    }
    return el;
  }

  const fleetOf = (key: string) => missionState.m.g.fleets.find((f) => f.key === key);
  const membersOf = (key: string) => {
    const f = fleetOf(key);
    return f ? f.projects.flatMap((p) => missionState.m.members.get(p.key) ?? []) : (missionState.m.members.get(key) ?? []);
  };

  /** What names a column or a ground with no Skipper: a project's badge and name, or a fleet's name, with how many sessions wait. */
  function headParts(key: string): HTMLElement[] {
    const waits = membersOf(key).filter((s) => s.state === "waiting").length;
    const roll = h("span", "mission-roll");
    if (waits) roll.appendChild(h("span", "w", tn("mission.wait", waits)));
    if (fleetOf(key)) return [h("span", "name", key.slice("fleet:".length) + " "), h("em", "", t("mission.fleet")), roll];
    const p = missionState.m.projects.get(key) ?? null;
    const text = h("span", "name", p?.name ?? t("sidebar.other"));
    return [p ? projectBadge(p) : h("span", "tree-icon", "…"), text, roll];
  }

  /** The projects with nothing: their badges and names, a fleet's together after its name. */
  function stripParts(): HTMLElement[] {
    return (plan?.quiet ?? []).map((q) => {
      const row = h("span", "quiet-row");
      if (q.fleet) row.append(h("span", "fleet", q.fleet.slice("fleet:".length)));
      for (const key of q.keys) {
        const p = missionState.m.projects.get(key)!;
        const el = h("span", "quiet-project");
        el.style.setProperty("--pc", accent(p));
        el.append(projectBadge(p), h("span", "name", p.name));
        row.append(el);
      }
      return row;
    });
  }

  /** Fills the board as the model has it now, at `width` unzoomed px. Returns the height it wants, open and folded. */
  function prepare(width: number): { open: number; least: number } {
    const now = Date.now();
    const m = (missionState.m = model());
    plan = planGraph(m.g, width);
    // The list's numbers, also for a Skipper with no card: one number picks one Skipper in both places.
    missionState.numbered = numberedSkippers().slice(0, Math.max(0, 9 - hooks.numberOffset())).map((e) => e.s!.id);

    const todo: { key: string; sig: string; el: HTMLElement }[] = [];
    const measure = (key: string, el: HTMLElement, html: HTMLElement, w: number) => {
      const sig = `${w}|${html.dataset.html}`;
      // A board that does not show yet measures 0: it is measured again when it does.
      if (measured.get(key)?.sig !== sig || !measured.get(key)!.h) todo.push({ key, sig, el });
    };
    const seen = new Set<string>();
    const face = (id: string, w: number) => {
      const s = m.sess.get(id)!;
      seen.add(id);
      const el = element(missionState.cards, id, "mission-card");
      if (!el.firstElementChild?.classList.contains("crew-text")) {
        delete el.dataset.html;
        el.replaceChildren(h("span", "crew-text"));
      }
      el.className = `mission-card crew${s.coordinator ? " admiral" : ""} ${s.state === "waiting" ? "waiting" : ""}`;
      const text = el.firstElementChild as HTMLElement;
      const n = missionState.numbered.indexOf(id);
      // Under its face, a Skipper goes by its project or its fleet.
      refill(text, faceParts(s, s.coordinator || !s.skipper ? cardName(s) : scopeName(s.skipper), n < 0 ? 0 : hooks.numberOffset() + n + 1, now, m.idx));
      if (s.coordinator) return;
      text.style.width = `${w - 24}px`;
      measure(id, text, text, w);
    };
    const agent = (id: string, w: number) => {
      const s = m.sess.get(id)!;
      seen.add(id);
      const el = element(missionState.cards, id, "mission-card");
      if (el.firstElementChild?.classList.contains("crew-text")) delete el.dataset.html;
      const kind = kindOf(s);
      el.className = `mission-card ${kind}`;
      el.style.setProperty("--pc", accent(placeOf(s)?.project ?? null));
      refill(el, cardParts(s, cardName(s), m.rows.get(id), now));
      if (kind === "quiet") return;
      el.style.width = `${w}px`;
      el.style.height = "";
      measure(id, el, el, w);
    };
    if (plan.admiral) face(plan.admiral, 0);
    const seenColumns = new Set<string>(m.g.fleets.map((f) => f.key));
    const cols = new Map<string, Column>();
    for (const c of plan.lines.flat().flatMap((g) => g.cols)) {
      cols.set(c.key, c);
      seenColumns.add(c.key);
      const col = element(missionState.clusters, c.key, "mission-cluster");
      if (c.skipper) {
        face(c.skipper, c.w);
        col.replaceChildren();
      } else {
        const head = headOf(col, c.key);
        head.style.width = `${c.w - 24}px`;
        measure(c.key, head, head, c.w);
      }
      const box = tileBox(c);
      for (const id of c.cards) agent(id, box.w);
    }
    sweep(missionState.cards, seen);
    sweep(missionState.clusters, seenColumns);
    if (plan.strip) {
      if (!stripEl.isConnected) items.append(stripEl);
      setClass(stripEl, "side", plan.strip.side);
      refill(stripEl, stripParts());
      Object.assign(stripEl.style, { width: `${plan.strip.w}px`, height: "" });
      measure("strip", stripEl, stripEl, plan.strip.w);
    } else stripEl.remove();
    // One layout for all that changed: every write is above, every read is here.
    for (const x of todo) measured.set(x.key, { sig: x.sig, h: x.el.offsetHeight });
    const lines = plan.admiral ? missionState.cards.get(plan.admiral)?.firstElementChild as HTMLElement | null : null;
    sizes = {
      admiral: lines?.offsetWidth ?? 0,
      text: (key) => measured.get(cols.get(key)?.skipper ?? key)?.h ?? 0,
      card: (id) => measured.get(id)?.h ?? 0,
      line: (id) => kindOf(m.sess.get(id)!) === "quiet",
      folds: (id) => kindOf(m.sess.get(id)!) === "working",
      strip: measured.get("strip")?.h ?? 0,
    };
    return heights(plan, sizes);
  }

  /** A column's or a ground's own name, when no Skipper names it. A click on it lights its first card. */
  function headOf(col: HTMLElement, key: string): HTMLElement {
    let head = col.firstElementChild as HTMLElement | null;
    if (!head) col.append((head = h("div", "mission-cluster-head")));
    refill(head, headParts(key));
    return head;
  }

  /** Puts the prepared board in `room` unzoomed px of height. */
  function place(room: number) {
    if (!plan || !sizes) return;
    const m = missionState.m;
    const p = (missionState.placed = layoutGraph(plan, sizes, room));
    for (const [id, r] of p.cards) {
      const el = missionState.cards.get(id)!;
      const s = m.sess.get(id)!;
      at(el, r);
      setClass(el, "lit", id === missionState.lit);
      setClass(el, "dim", dimmed(s));
      setClass(el, "line", p.folded.has(id));
      const f = p.faces.get(id);
      if (f) el.style.setProperty("--face", `${f.w}px`);
      if (f) (el.firstElementChild as HTMLElement).style[s.coordinator ? "marginLeft" : "marginTop"] = `${s.coordinator ? f.w + 28 : f.h + 12}px`;
      const label = t("mission.tileLabel", { title: cardName(s), state: stateLabel(s) });
      if (el.getAttribute("aria-label") !== label) el.setAttribute("aria-label", label);
    }

    const keys = new Set<string>();
    for (const g of p.grounds) {
      keys.add(g.key);
      let el = grounds.get(g.key);
      if (!el) {
        grounds.set(g.key, (el = h("div", "mission-ground")));
        items.prepend(el);
      }
      setClass(el, "fleet", !!g.fleet);
      if (g.fleet) el.style.setProperty("--gc", String(faceSig(g.fleet)[1]));
      at(el, g);
    }
    sweep(grounds, keys);

    for (const [key, c] of p.clusters) {
      const el = element(missionState.clusters, key, "mission-cluster");
      const fleet = fleetOf(key);
      const list = membersOf(key);
      const skipper = fleet ? fleet.skipper : m.g.projects.concat(m.g.fleets.flatMap((f) => f.projects)).find((x) => x.key === key)?.skipper;
      setClass(el, "fleet", !!fleet);
      setClass(el, "rule", !!c.rule);
      setClass(el, "dim", !skipper && ((list.length > 0 && list.every((s) => isDone(s) && !failed(s))) || (!!m.found && !list.some((s) => m.found!.has(s.id)))));
      el.style.setProperty("--pc", fleet ? "var(--accent)" : accent(m.projects.get(key) ?? null));
      el.style.setProperty("--face", `${p.face}px`);
      at(el, c);
      if (fleet) {
        if (fleet.skipper) el.replaceChildren();
        else headOf(el, key);
      } else if (!skipper) (el.firstElementChild as HTMLElement).style.top = `${missionTop(key)}px`;
    }
    // A fleet with nothing at work has no ground: the strip names it.
    for (const [key, el] of missionState.clusters) if (!p.clusters.has(key)) (el.remove(), missionState.clusters.delete(key));

    if (p.strip) {
      at(stripEl, p.strip);
      setClass(stripEl, "dim", !!m.found);
    }

    // Plans: captions.
    for (const pl of p.plans) {
      let el = missionState.plans.get(pl.key);
      if (!el) {
        missionState.plans.set(pl.key, (el = h("div", "mission-plan")));
        items.appendChild(el);
      }
      const text = t("mission.plan", { title: pl.plan.title, done: pl.plan.done, total: pl.plan.cards.length });
      if (el.textContent !== text) el.textContent = el.title = text;
      setClass(el, "dim", pl.plan.cards.length > 0 && pl.plan.cards.every((id) => isDone(m.sess.get(id)!)));
      at(el, pl);
    }
    sweep(missionState.plans, new Set(p.plans.map((pl) => pl.key)));

    drawStrings();
    faces.placeFaces(p, m.sess, lookOf, (id) => `${id === missionState.lit ? "lit" : ""} ${missionState.cards.get(id)?.classList.contains("dim") ? "dim" : ""}`);
  }

  /** From a column's top to its name: a badge stands over it, where a face would. */
  const missionTop = (key: string) => {
    const p = missionState.placed;
    const c = p.clusters.get(key)!;
    const bus = p.buses.find((b) => Math.abs(b.top + 10 - c.y) < 1);
    return bus ? (bus.inner + 2 - c.y) * 2 + p.face + 8 : 0;
  };

  /**
   * The connectors. The picture has one from Admiral to each Skipper that has no fleet Skipper, from a fleet Skipper to its
   * project Skippers, and from a Skipper to its agents. The ledger has one from an owner to the pane its work went to; it
   * takes the place of the picture's where they are the same. Solid: work runs on the child's side, or the line is the
   * picture's own. Dotted: the parent waits on a hand-off it sent, or on a task whose child ended its turn, or holds a result
   * it has not reported yet. The color is the child's state, or the strongest under it: a child that needs you draws amber,
   * so Needs you traces up to its Skipper and to Admiral. A failure traces the same way, in red.
   */
  function drawStrings() {
    const { m, placed: p } = missionState;
    const strs = m.strs;
    const kids = new Map<string, string[]>();
    const under = (from: string, to: string) => {
      const list = kids.get(from);
      if (list) list.push(to);
      else kids.set(from, [to]);
    };
    const crew: [string, string][] = [];
    for (const [id, a] of p.at) {
      const from = p.faces.has(id) ? (a.owner ?? m.g.admiral) : a.rail?.owner;
      if (from) crew.push([from, id]);
    }
    for (const [from, to] of crew) under(from, to);
    for (const x of strs) if (x.row.state !== "done") under(x.from, x.to);
    const known = new Map<string, Link["state"]>();
    const RANK = { done: 0, idle: 0, working: 1, failed: 2, waiting: 3 };
    /** The strongest of a session and what is under it. A child's own work stays the child's: only a need or a failure goes up. */
    const stateOf = (id: string): Link["state"] => {
      const was = known.get(id);
      if (was) return was;
      const s = m.sess.get(id)!;
      const kind = kindOf(s);
      let state: Link["state"] = kind === "quiet" ? (s.state === "done" ? "done" : "idle") : kind;
      known.set(id, state);
      for (const k of kids.get(id) ?? []) {
        const c = stateOf(k);
        if (RANK[c] > 1 && RANK[c] > RANK[state]) state = c;
      }
      known.set(id, state);
      return state;
    };
    const links: Link[] = [];
    const done = new Set<string>();
    // Two rows to one child: the open one draws, a result waits under it.
    for (const st of [...strs].sort((a, b) => Number(a.row.state === "done") - Number(b.row.state === "done"))) {
      // Admiral's hand-off to a Skipper of a fleet shows on the fleet Skipper's line to it: one line into each face.
      const from = p.faces.has(st.to) && st.from === m.g.admiral ? (p.at.get(st.to)?.owner ?? st.from) : st.from;
      const key = `${from}>${st.to}`;
      const d = done.has(key) ? null : route(p, from, st.to);
      if (!d) continue;
      done.add(key);
      const child = m.sess.get(st.to)!;
      const r = st.row;
      const line: Link["line"] = r.state === "done" ? "result" : r.kind === "handoff" ? (r.state === "sent" ? "wait" : "solid") : child.state === "working" || child.state === "waiting" ? "solid" : "wait";
      links.push({ key, d, state: line === "result" ? "done" : stateOf(st.to), line, dim: dimmed(child) });
    }
    for (const [from, to] of crew) {
      const key = `${from}>${to}`;
      const d = done.has(key) ? null : route(p, from, to);
      if (d) links.push({ key, d, state: stateOf(to), line: "solid", dim: dimmed(m.sess.get(to)!) });
    }
    drawConnectors(links);
    // The box holds every connector, so WebKit repaints them as its own content.
    const [w, ht] = [String(Math.ceil(p.w)), String(Math.ceil(p.h))];
    if (strings.getAttribute("width") !== w) strings.setAttribute("width", w);
    if (strings.getAttribute("height") !== ht) strings.setAttribute("height", ht);
  }

  return { prepare, place };
}
