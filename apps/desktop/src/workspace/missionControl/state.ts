/**
 * What stands on the Crew view for each session: the lines beside a face, and
 * the inside of an agent's little terminal. All of it from what the board
 * already holds (the session, its program's report, the ledger rows). No read
 * of its own, and no reading of screens.
 *
 * Admiral or a Skipper has three lines, as in the Skippers list: its name with
 * the model's icon and the number key; its work; its state. The work is the
 * open hand-off it got, else the first open task it owns; while it needs you,
 * what its program reports. The state is the list's own word and mark, with
 * the time in it or the cause of a wait, then the open hand-offs and tasks,
 * and how many of their panes wait.
 *
 * An agent has its icon and its name, then what it is on, then its state.
 */
import type { SessionInfo } from "../../platform/types";
import { hostCan } from "../../app/hostCaps";
import { sessions } from "../../app/state";
import { agentIcon } from "../../appearance/agentIcon";
import { stateIcon } from "../../appearance/stateIcon";
import { h } from "../../ui/dom";
import { type MessageKey, t, tn } from "../../i18n";
import { clockTime } from "../../i18n/time";
import { type Entry, ledgerTitle } from "../ledger";
import { agentFailed } from "../model";
import { childrenNote, reported, reportedFailed, statusNote } from "../programStatus";
import { skipperStateWord, type Word } from "../skippersView";
import { sinceAt, sinceText } from "./model";

/** waiting_cause (#226) in plain words. A cause this page does not know shows no detail. */
const CAUSE: Record<string, MessageKey> = {
  bell: "mission.win.cause.bell",
  prompt: "mission.win.cause.prompt",
  title: "mission.win.cause.title",
  report: "mission.win.cause.report",
};

const cause = (s: SessionInfo) => (s.state === "waiting" && s.waiting_cause && CAUSE[s.waiting_cause] ? t(CAUSE[s.waiting_cause]) : "");

/** The state word's detail: the time in the state, or when it ended. */
function detail(s: SessionInfo, now: number): string {
  if (s.state === "working" || s.state === "waiting") return sinceText(s, now);
  const at = sinceAt(s);
  return s.state === "done" && at !== undefined ? clockTime(at) : "";
}

// ---- An agent ----

/** The agent, its turn or its shell ended with an error. */
export const failed = (s: SessionInfo) => s.state !== "waiting" && (agentFailed(s) || reportedFailed(s) || (s.state === "done" && !!s.exit_code));

/** What a session's terminal looks like. Only `working` folds; `quiet` is one line in any case. */
export type Kind = "waiting" | "failed" | "working" | "quiet";
export const kindOf = (s: SessionInfo): Kind => (s.state === "waiting" ? "waiting" : failed(s) ? "failed" : s.state === "working" ? "working" : "quiet");

/** An agent's state: the word the Skippers list uses, or how a shell ended. */
function wordOf(s: SessionInfo): Word {
  const icon = stateIcon(s);
  const mark = () => (icon.childElementCount ? icon : null);
  switch (kindOf(s)) {
    case "waiting": return { key: "needs", text: t("skippers.wordNeeds"), mark };
    case "failed": return { key: "watch-failed", text: t("mission.failed"), mark };
    case "working": return { key: "working", text: t("skippers.wordWorking"), mark };
  }
  if (s.state === "done") return { key: "done", text: t("mission.exited"), mark };
  if (s.unread) return { key: "done", text: t("skippers.wordDone"), mark };
  return { key: "idle", text: t(s.role === "shell" ? "mission.atPrompt" : "skippers.wordIdle"), mark };
}

/** What an agent is on: what its program reports while it needs you or failed, else its task. "" when that says no more than its name. */
function workOf(s: SessionInfo, name: string, row: Entry | undefined): string {
  const task = row ? ledgerTitle(row) : "";
  const code = s.exit_code || s.agent_exit;
  const kind = kindOf(s);
  const text =
    kind === "waiting" ? reported(s)?.msg?.trim() || statusNote(s) || task
      : kind === "failed" ? reported(s)?.msg?.trim() || (code ? t("mission.exitedWith", { code }) : task)
        : statusNote(s) || task || (s.role === "shell" ? (s.foreground_program ?? "") : "");
  return text === name ? "" : text;
}

/** An agent's little terminal, for `refill`: the head, which is all of it while it is one line, and the body. */
export function cardParts(s: SessionInfo, name: string, row: Entry | undefined, now: number): HTMLElement[] {
  const word = wordOf(s);
  const head = h("span", "head");
  head.append(agentIcon(s), h("span", "t", name), h("span", "mark"), h("span", "at", sinceText(s, now)));
  const mark = word.mark();
  if (mark) head.querySelector(".mark")!.append(mark);
  const body = h("span", "body");
  const work = workOf(s, name, row);
  if (work) body.append(h("span", "m", work));
  body.append(stateLine(wordOf(s), [work ? "" : cause(s), kindOf(s) === "failed" ? sinceText(s, now) : detail(s, now), childrenNote(s)]));
  head.title = [name, work, word.text].filter(Boolean).join(" · ");
  return [head, body];
}

// ---- The ledger ----

/**
 * The ledger rows, indexed once per draw. For the faces, the open rows
 * (not finished, not done): tasks by owner, hand-offs by pane, and every open
 * hand-off. For a Skipper's panel, `paneHandoffs`: its hand-offs not yet
 * finished, done ones too.
 */
export interface LedgerIndex {
  tasks: Map<string, Entry[]>;
  handoffs: Map<string, Entry[]>;
  open: Entry[];
  paneHandoffs: Map<string, Entry[]>;
}

/** Indexes `rows`. */
export function indexLedger(rows: readonly Entry[]): LedgerIndex {
  const idx: LedgerIndex = { tasks: new Map(), handoffs: new Map(), open: [], paneHandoffs: new Map() };
  const put = (map: Map<string, Entry[]>, key: string, r: Entry) => {
    const list = map.get(key);
    if (list) list.push(r);
    else map.set(key, [r]);
  };
  for (const r of rows) {
    if (r.bucket === "finished") continue;
    if (r.kind === "handoff" && r.pane_id) put(idx.paneHandoffs, r.pane_id, r);
    if (r.state === "done") continue;
    if (r.kind === "task") put(idx.tasks, r.owner, r);
    else if (r.kind === "handoff") {
      idx.open.push(r);
      if (r.pane_id) put(idx.handoffs, r.pane_id, r);
    }
  }
  return idx;
}

// ---- Admiral and the Skippers ----

/** A state in its color: the mark, the word, then `notes`, quiet. The Skippers list's look (skippers.css). */
function stateLine(word: Word, notes: string[]): HTMLElement {
  const el = h("span", "mission-state");
  const w = h("span", `sk-state w-${word.key}`);
  const m = word.mark();
  if (m) w.appendChild(m);
  w.append(word.text);
  el.appendChild(w);
  const note = notes.filter(Boolean).join(" · ");
  if (note) el.appendChild(h("span", "note", `· ${note}`));
  el.title = [word.text, note].filter(Boolean).join(" · ");
  return el;
}

/** The lines beside a face, for `refill`. `num`: its number key, 0 for none. `idx`: the board's ledger index for this draw. */
export function faceParts(s: SessionInfo, name: string, num: number, now: number, idx: LedgerIndex): HTMLElement[] {
  const top = h("span", "crew-title");
  top.append(name);
  if (s.skipper?.startsWith("fleet:")) top.append(" ", h("em", "", t("mission.fleet")));
  // The model's icon and the number stand at the foot of the face, so a long name takes its lines alone.
  const badge = h("span", "crew-badge");
  badge.append(agentIcon(s));
  if (num) badge.append(h("span", "num", String(num)));
  top.append(" ", badge);
  const owner = s.coordinator ? "grand" : (s.skipper ?? "");
  const tasks = idx.tasks.get(owner) ?? [];
  const handoffs = s.coordinator ? idx.open : (idx.handoffs.get(s.id) ?? []);
  const current = (s.coordinator ? null : handoffs[0]) ?? tasks[0] ?? handoffs[0];
  const ask = s.state === "waiting" ? reported(s)?.msg?.trim() || statusNote(s) : "";
  const work = ask || (current ? ledgerTitle(current) : "");
  const parts = [top];
  if (work) {
    const el = h("span", `crew-work${ask ? " ask" : ""}`, work);
    el.title = work;
    parts.push(el);
  }
  const waits = tasks.filter((r) => r.pane_id && sessions.get(r.pane_id)?.state === "waiting").length;
  const counts = hostCan("ledger")
    ? [s.coordinator && handoffs.length ? tn("mission.win.handoffs", handoffs.length) : "", tasks.length ? tn("mission.win.tasks", tasks.length) : "", waits ? tn("mission.win.waiting", waits) : ""]
    : [];
  const word = skipperStateWord(owner) ?? wordOf(s);
  parts.push(stateLine(word, [ask ? "" : cause(s), detail(s, now), ask ? "" : s.state === "waiting" ? "" : statusNote(s), childrenNote(s), ...counts]));
  return parts;
}
