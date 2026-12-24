/**
 * The Ledger's Schedules tab (#262): one row for each schedule, and a
 * schedule's series in the same tab. A row's ⋯ and a right-click open its
 * menu; a series has Run now, Pause and ⋯ under its name. What they do is in
 * ledger.ts and scheduleActions.ts.
 *
 * A row is the Skippers row: the face of the Skipper that gets the task, or
 * the project's letters in the same box; beside it the name, when it runs,
 * and its state with the time to the next run. A click or Enter opens the
 * series: the same face and lines as a head, with the target in words, then
 * the runs, newest first. A run is an ordinary ledger row; its agent step is
 * a child row under it. A click on a run opens its result; on an agent step,
 * its pane while it runs, else its result. The back button or Esc goes back
 * to the list.
 */
import { skiffAgentName, skipperWord } from "../app/skiffAgent";
import { S, sessions } from "../app/state";
import { FAILED, OK, workingIcon } from "../appearance/stateIcon";
import { hhmm, whenWords } from "../appearance/whenSentence";
import { countdown } from "../app/usageModel";
import type { HostRoute } from "../platform/invoke";
import { accent } from "../app/stateQueries";
import { type MessageKey, t } from "../i18n";
import { dateTime, parseUtc } from "../i18n/time";
import { smallButton } from "../ui/controls";
import { button, h } from "../ui/dom";
import { icon } from "../ui/icons";
import { faceMark, hasFace, stateMark, type Mark } from "./ledgerMarks";
import { scopeFleet } from "./model";
import { skipperFace } from "./skipperFace";
import { titleOf, type Entry } from "./ledgerStore";
import { scheduleActs, scheduleFailure, type ScheduleAct } from "./scheduleActions";
import { schedules, targetProject, targetScope, targetWords, type Run, type Schedule } from "./scheduleStore";

const DOTS = '<circle cx="5" cy="12" r="1"></circle><circle cx="12" cy="12" r="1"></circle><circle cx="19" cy="12" r="1"></circle>';
const PAUSE = '<path d="M9 6v12M15 6v12"></path>';
const TERMINAL = '<path d="M5 7l5 5-5 5M13 17h6"></path>';
const BACK = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M6.5 1.5 3 5l3.5 3.5"/></svg>';

/** The schedule shows under the panel's filter: All projects, a fleet, or one project. */
function scheduleInView(s: Schedule, filter: string | null): boolean {
  if (filter === null) return true;
  const ps = [s.project, targetProject(s)].filter((p): p is string => !!p);
  const fleet = scopeFleet(filter);
  // A fleet Skipper's schedule shows under its fleet.
  if (fleet !== null) return s.owner === filter || ps.some((p) => S.projects.find((x) => x.name === p)?.fleet === fleet);
  return ps.includes(filter);
}

export const shownSchedules = (filter: string | null) => schedules.filter((s) => scheduleInView(s, filter));

/** The word class of an outcome: ok, run, bad, none. */
function tone(last: Schedule["last"] | Run["status"]): string {
  if (last === "succeeded") return "ok";
  if (last === "running") return "run";
  if (last === "failed") return "bad";
  return "none";
}

/** The mark of an outcome. */
const MARK: Record<string, Mark> = { ok: "closed", run: "working", bad: "failed", none: "none" };

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/**
 * The time to the next run: "in 5 h". An older Host sends the time on its own
 * clock only, so that shows. Empty while no run is ahead.
 */
function nextText(s: Pick<Schedule, "next" | "next_at">): string {
  const at = parseUtc(s.next_at);
  // The Host starts a due run within the minute: never "in 0 min".
  if (!Number.isNaN(at)) return countdown(Math.max(at, Date.now() + 60_000), Date.now());
  return s.next ? shortNext(s.next) : "";
}

/** A run's start in the app's time zone: "Nov 11, 01:30". An older Host's own text otherwise. */
function runAt(r: Run): string {
  const at = parseUtc(r.row.sent_at);
  return Number.isNaN(at) ? r.at : dateTime(at);
}

/** An older Host's `Nov 11 01:30` short: the time today, the weekday and time this week, else the date. */
function shortNext(next: string): string {
  const m = /^([A-Z][a-z]{2}) (\d{1,2}) (\d{2}:\d{2})$/.exec(next);
  if (!m) return next;
  const now = new Date();
  const month = MONTHS.indexOf(m[1]);
  let year = now.getFullYear();
  if (month < now.getMonth() - 6) year++;
  const at = new Date(year, month, Number(m[2]));
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const days = Math.round((at.getTime() - today.getTime()) / 86_400_000);
  const time = hhmm(m[3].split(":").map(Number) as [number, number]);
  if (days === 0) return time;
  if (days > 0 && days < 7) return `${DAYS[at.getDay()]} ${time}`;
  return `${m[1]} ${m[2]}`;
}

/** The project's letters in its color, else nothing. */
export function tag(project: string | null): HTMLElement | null {
  const p = project ? S.projects.find((x) => x.name === project) : null;
  if (!p) return null;
  const el = h("span", "lg-tag", p.short);
  el.style.setProperty("--pc", accent(p));
  return el;
}

export const lastWord = (last: Schedule["last"] | Run["status"]) => (last ? t(`schedules.last.${last}` as MessageKey) : t("schedules.noRun"));

/** A fleet Skipper's name, as its session has it: "Harbor Skipper". */
export const fleetSkipperName = (fleet: string) => `${fleet} ${skipperWord()}`;

/** A Skipper by its owner key, as its session is named: "Admiral", "Harbor Skipper", "gesher Skipper". */
function skipperOwnerName(owner: string): string {
  if (owner === "grand") return skiffAgentName();
  return owner.startsWith("fleet:") ? fleetSkipperName(owner.slice(6)) : `${owner} ${skipperWord()}`;
}

export const targetText = (s: Schedule) => targetWords(s, { skipper: skipperOwnerName, command: t("schedules.targetCommand"), nothing: t("schedules.nothing") });

/**
 * Who gets the task, in the Skippers row's face box: the Skipper's face, else
 * the project's letters, else a prompt sign. Its name and tooltip say the
 * target in words.
 */
function lead(s: Schedule): HTMLElement {
  const scope = targetScope(s);
  const project = scope === undefined ? targetProject(s) : null;
  const box = h("span", "sc-face");
  box.append(scope !== undefined ? skipperFace(scope, 48) : tag(project) ?? icon(TERMINAL));
  box.title = [project, targetText(s)].filter(Boolean).join(": ");
  box.setAttribute("role", "img");
  box.setAttribute("aria-label", box.title);
  return box;
}

/** A schedule's state: its mark, the word of a state that needs one, and the time to the next run. */
interface State {
  key: "ok" | "run" | "bad" | "none" | "paused";
  word: string;
  next: string;
}

function stateOf(s: Schedule): State {
  if (s.paused_at) return { key: "paused", word: t("schedules.statePaused"), next: "" };
  if (s.last === "running") return { key: "run", word: t("schedules.stateRunning"), next: "" };
  const at = nextText(s);
  if (s.last === "failed") return { key: "bad", word: t("schedules.stateFailed"), next: at && t("schedules.thenNext", { at }) };
  return { key: s.last === "succeeded" ? "ok" : "none", word: "", next: at && t("schedules.nextAt", { at }) };
}

const stateWords = (st: State) => [st.word, st.next].filter(Boolean).join(" · ");

/** What the state lines say now. The panel draws again when this changes: the time to a run moves with the clock. */
export const scheduleClock = () => schedules.map((s) => stateWords(stateOf(s))).join("\n");

/** The state line. Its tooltip has the date and time of the next run. */
function stateLine(s: Schedule): HTMLElement {
  const st = stateOf(s);
  const line = h("span", `sc-state ${st.key}`);
  const mark = st.key === "run" ? workingIcon() : st.key === "none" ? h("span", "lg-dot") : icon({ ok: OK, bad: FAILED, paused: PAUSE }[st.key]);
  const words = h("span", "sc-state-text");
  if (st.word) words.append(h("b", "", st.word));
  if (st.next) words.append(st.word ? ` · ${st.next}` : st.next);
  line.append(mark, words);
  const at = parseUtc(s.next_at);
  if (!s.paused_at && !Number.isNaN(at)) line.title = dateTime(at);
  return line;
}

/** The three lines beside the face: the name, when it runs, its state. */
function lines(s: Schedule): HTMLElement {
  const text = h("span", "sc-text");
  const name = h("span", "sc-name", s.name);
  const when = h("span", "sc-when", whenWords(s.cron, s.when));
  // A long one is cut in the list.
  name.title = s.name;
  when.title = when.textContent ?? "";
  text.append(name, when, stateLine(s));
  return text;
}

/** What the person can do to a schedule, on the Host it was drawn from. */
interface ScheduleCtl {
  on: HostRoute | null;
  act: (s: Schedule, a: ScheduleAct) => void;
  /** The menu at a point. `all`: with Run now and Pause, which a series shows as buttons. */
  menu: (s: Schedule, x: number, y: number, all: boolean) => void;
  /** The schedule whose menu is open. */
  menuOf: string | null;
}

/** A click does not take the keys: the terminal or the row that has them keeps them. */
const keepKeys = (b: HTMLElement) => b.addEventListener("mousedown", (e) => e.preventDefault());

/** The ⋯ of a schedule. */
function moreButton(s: Schedule, c: ScheduleCtl, all: boolean): HTMLElement {
  const b = button("sc-more", "", () => {
    const r = b.getBoundingClientRect();
    c.menu(s, r.left, r.bottom, all);
  });
  b.dataset.uid = s.uid;
  b.tabIndex = -1;
  b.setAttribute("aria-label", t("sidebar.menu", { name: s.name }));
  b.setAttribute("aria-haspopup", "menu");
  b.setAttribute("aria-expanded", String(c.menuOf === s.uid));
  b.append(icon(DOTS));
  keepKeys(b);
  b.addEventListener("click", (e) => e.stopPropagation());
  return b;
}

/** The CLI's line for the last action that failed, by its schedule. */
function failure(s: Schedule, c: ScheduleCtl): HTMLElement[] {
  const text = scheduleFailure(s, c.on);
  if (!text) return [];
  const e = h("div", "sc-err", text);
  e.setAttribute("role", "alert");
  return [e];
}

/** One schedule, and its failure under it. */
function item(s: Schedule, open: (uid: string) => void, c: ScheduleCtl): HTMLElement[] {
  const row = h("div", "lg-row sc-row" + (s.paused_at ? " paused" : ""));
  row.dataset.key = `sc:${s.uid}`;
  row.tabIndex = -1;
  const who = lead(s);
  row.setAttribute("aria-label", [s.name, whenWords(s.cron, s.when), stateWords(stateOf(s)), who.title].filter(Boolean).join(", "));
  row.append(who, lines(s), moreButton(s, c, true));
  row.addEventListener("click", () => open(s.uid));
  row.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    c.menu(s, e.clientX, e.clientY, true);
  });
  return [row, ...failure(s, c)];
}

/** What a run row and an agent step row do on a click. */
interface SeriesActs {
  /** The run's or step's result, when the Host has it. */
  result: (r: Entry) => (() => void) | null;
  /** The step's live pane. */
  pane: (r: Entry) => (() => void) | null;
}

/** The right-hand word of a run: how the command ended, else the status. */
function runWord(r: Run): string {
  if (r.status === "pending" || r.status === "running") return lastWord(r.status);
  return r.row.ref || lastWord(r.status);
}

function runRow(r: Run, a: SeriesActs): HTMLElement[] {
  const click = a.result(r.row);
  const row = h("div", `lg-row sr-run ${tone(r.status)}` + (click ? "" : " dead"));
  row.dataset.key = r.row.uid;
  row.tabIndex = -1;
  row.setAttribute("aria-label", `${runAt(r)}, ${runWord(r)}`);
  row.append(stateMark(MARK[tone(r.status)]), h("span", "lg-title", runAt(r)), h("span", "lg-pane", runWord(r)));
  if (click) row.addEventListener("click", click);
  const kids = r.kids.map((k) => {
    const live = k.state !== "done" ? a.pane(k) : null;
    const go = live ?? a.result(k);
    const kid = h("div", `lg-row kid s-${k.state === "done" ? "done" : k.state === "pending" ? "pending" : "sent"}` + (k.kind === "handoff" ? " head" : "") + (go ? "" : " dead"));
    kid.dataset.key = k.uid;
    kid.tabIndex = -1;
    kid.setAttribute("aria-label", titleOf(k));
    const where = k.pane_id ? sessions.get(k.pane_id)?.name ?? k.type ?? "" : k.type ?? "";
    kid.append(k.kind === "handoff" && hasFace(k.project) ? faceMark(k.project) : stateMark(k.state === "done" ? "closed" : k.state === "pending" ? "none" : "working"), h("span", "lg-title", k.kind === "handoff" ? t("schedules.handoff") : k.task), h("span", "lg-pane", where));
    if (go) kid.addEventListener("click", go);
    return kid;
  });
  return [row, ...kids];
}

/** The series head: the way back, then the list's own row with the target in words under it, then the buttons. */
function seriesHead(s: Schedule, back: () => void, c: ScheduleCtl): HTMLElement {
  const head = h("div", "sr-head" + (s.paused_at ? " paused" : ""));
  const b = button("sr-back", "", back);
  b.innerHTML = BACK;
  b.append(h("span", "", t("ledger.tabSchedules")));
  b.setAttribute("aria-label", t("schedules.back"));
  keepKeys(b);
  // The command, when its agent step runs, and the target.
  const gate = !s.target ? "" : s.gate && s.gate !== "always" ? `, ${t(`schedules.gate.${s.gate}` as MessageKey)}: ` : ", ";
  const target = (s.command ? t("schedules.command") + gate : "") + (!s.command || s.target ? targetText(s) : "");
  const acts = h("div", "sr-acts");
  const { runNow, pause } = scheduleActs(s, c.on);
  for (const x of [runNow, pause]) {
    const a = smallButton(x.label, () => c.act(s, x.act));
    a.disabled = x.off;
    keepKeys(a);
    acts.append(a);
  }
  acts.append(moreButton(s, c, false));
  const text = lines(s);
  text.append(h("span", "sr-target", target), acts, ...failure(s, c));
  const who = h("div", "sr-who");
  who.append(lead(s), text);
  head.append(b, who);
  return head;
}

/** The tab's rows: the list, or the series of `open`. The head of a series goes above the list. */
export function scheduleView(filter: string | null, open: string | null, acts: SeriesActs & ScheduleCtl & { open: (uid: string) => void; back: () => void }): { head: HTMLElement | null; rows: HTMLElement[] } {
  const s = open ? schedules.find((x) => x.uid === open) : null;
  if (s) {
    const rows: HTMLElement[] = [h("div", "lg-sec", t("schedules.runs"))];
    if (!s.runs.length) rows.push(h("div", "lg-empty", t("schedules.noRuns")));
    for (const r of s.runs) rows.push(...runRow(r, acts));
    return { head: seriesHead(s, acts.back, acts), rows };
  }
  const list = shownSchedules(filter);
  if (!list.length) return { head: null, rows: [h("div", "lg-empty", t("schedules.none"))] };
  return { head: null, rows: list.flatMap((x) => item(x, acts.open, acts)) };
}
