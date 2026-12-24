/**
 * The Ledger's Schedules tab (#262): one item of two lines for each
 * schedule, and a schedule's series in the same tab. Read-only, as the Tasks
 * tab: only the CLI and Settings › Schedules change schedules.
 *
 * An item: the mark of the last run, the name and the next run; under them the
 * When words, the target and the last outcome. A click or Enter opens the series: a
 * head with the name, the When words, the target and the next run, then the
 * runs, newest first. A run is an ordinary ledger row; its agent step is a
 * child row under it. A click on a run opens its result; on an agent step,
 * its pane while it runs, else its result. ← or Esc goes back to the list.
 */
import { skiffAgentName, skipperWord } from "../app/skiffAgent";
import { S, sessions } from "../app/state";
import { accent } from "../app/stateQueries";
import { type MessageKey, t } from "../i18n";
import { aheadWhen, dateTime, parseUtc } from "../i18n/time";
import { h } from "../ui/dom";
import { faceMark, hasFace, stateMark, type Mark } from "./ledgerMarks";
import { scopeFleet } from "./model";
import { skipperFace } from "./skipperFace";
import { titleOf, type Entry } from "./ledgerStore";
import { schedules, targetProject, targetScope, targetWords, type Run, type Schedule } from "./scheduleStore";

const CHEV = '<svg viewBox="0 0 10 10" fill="none" stroke="currentColor" stroke-width="1.3"><path d="M3.5 1.5 7 5 3.5 8.5"/></svg>';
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
 * The next run, short, in the app's time zone: the time today, the weekday
 * and time this week, else the date. The cron runs on the Host's clock.
 */
function nextText(s: Pick<Schedule, "next" | "next_at">): string {
  const at = parseUtc(s.next_at);
  if (!Number.isNaN(at)) return aheadWhen(at);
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
  if (days === 0) return m[3];
  if (days > 0 && days < 7) return `${DAYS[at.getDay()]} ${m[3]}`;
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

/** What leads the target: the face of the Skipper it goes to, else the project's letters. */
function lead(s: Schedule): HTMLElement | null {
  const scope = targetScope(s);
  return scope === undefined ? tag(targetProject(s)) : skipperFace(scope, 16);
}

/** One schedule: two lines. */
function item(s: Schedule, open: (uid: string) => void): HTMLElement {
  const row = h("div", "lg-row sc-row" + (s.paused_at ? " paused" : ""));
  row.dataset.key = `sc:${s.uid}`;
  row.tabIndex = -1;
  row.setAttribute("aria-label", `${s.name}, ${s.paused_at ? t("schedules.paused") : lastWord(s.last)}`);
  const target = h("span", "sc-target");
  const who = lead(s);
  if (who) target.append(who);
  target.append(h("span", "sc-target-name", targetText(s)));
  const chev = h("span", "sc-chev");
  chev.innerHTML = CHEV;
  const top = h("span", "sc-line");
  top.append(h("span", "sc-name", s.name), h("span", "sc-next", s.next ? nextText(s) : t("schedules.paused")));
  const sub = h("span", "sc-line sc-sub");
  sub.append(h("span", "sc-when", s.when), target, h("span", `sc-last ${tone(s.last)}`, s.last ? lastWord(s.last) : ""));
  const text = h("span", "sc-text");
  text.append(top, sub);
  row.append(stateMark(s.paused_at ? "none" : MARK[tone(s.last)]), text, chev);
  row.addEventListener("click", () => open(s.uid));
  return row;
}

/** The column heads of the list. */
function cols(): HTMLElement {
  const row = h("div", "sc-cols");
  row.append(h("span", "", t("schedules.colSchedule")), h("span", "", t("schedules.colNext")), h("span", "", t("schedules.colLast")));
  return row;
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

/** The series head: back, the name and the next run; under it the words and the target. */
function seriesHead(s: Schedule, back: () => void): HTMLElement {
  const head = h("div", "sr-head");
  const b = h("button", "sr-back");
  (b as HTMLButtonElement).type = "button";
  b.innerHTML = BACK;
  b.setAttribute("aria-label", t("schedules.back"));
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("click", back);
  // The command, when its agent step runs, and the target with its Skipper's face.
  const gate = !s.target ? "" : s.gate && s.gate !== "always" ? `, ${t(`schedules.gate.${s.gate}` as MessageKey)}: ` : ", ";
  const when = h("span", "sr-when", `${s.when} · ${s.command ? t("schedules.targetCommand") + gate : ""}`);
  if (!s.command || s.target) {
    const scope = targetScope(s);
    if (scope !== undefined) when.append(skipperFace(scope, 16));
    when.append(targetText(s));
  }
  head.append(
    b,
    h("span", "sr-name", s.name),
    h("span", "sr-next", s.next ? t("schedules.nextAt", { at: nextText(s) }) : t("schedules.paused")),
    when,
  );
  return head;
}

/** The tab's rows: the list, or the series of `open`. The head of a series goes above the list. */
export function scheduleView(filter: string | null, open: string | null, acts: SeriesActs & { open: (uid: string) => void; back: () => void }): { head: HTMLElement | null; rows: HTMLElement[] } {
  const s = open ? schedules.find((x) => x.uid === open) : null;
  if (s) {
    const rows: HTMLElement[] = [h("div", "lg-sec", t("schedules.runs"))];
    if (!s.runs.length) rows.push(h("div", "lg-empty", t("schedules.noRuns")));
    for (const r of s.runs) rows.push(...runRow(r, acts));
    return { head: seriesHead(s, acts.back), rows };
  }
  const list = shownSchedules(filter);
  if (!list.length) return { head: null, rows: [h("div", "lg-empty", t("schedules.none"))] };
  return { head: null, rows: [cols(), ...list.map((x) => item(x, acts.open))] };
}
