/**
 * Settings › Schedules (#262): a Host page with one row for each schedule,
 * with Run now, Pause or Resume, Edit and −. Add… and Edit open the
 * schedule's page in the Ledger (schedulePage.ts). Each change runs
 * `skiff schedule` on the Host.
 */
import { hostCan } from "../app/hostCaps";
import { pageRoute, type HostRoute } from "../platform/invoke";
import { t } from "../i18n";
import { smallButton } from "../ui/controls";
import { h } from "../ui/dom";
import { rune } from "../ui/runes";
import { whenWords } from "./whenSentence";
import { lastWord, tag, targetText } from "../workspace/ledgerSchedules";
import { dateTime, parseUtc } from "../i18n/time";
import { confirmDelete, scheduleAct, scheduleActs, type ScheduleAct } from "../workspace/scheduleActions";
import { settled, unsaved } from "../workspace/schedulePage";
import { loadSchedules, schedules, targetProject, type Schedule } from "../workspace/scheduleStore";

/** What survives a redraw of the page: the line of the last change that failed. */
interface SchedulesState {
  error: string | null;
}

export const schedulesState = (): SchedulesState => ({ error: null });

interface SchedulesCtx {
  render: () => void;
  /** Opens a schedule's page, or with null the page of a new one. */
  open: (uid: string | null) => void;
}

/** Run now, Pause, Resume or Delete on the Host the page was drawn from. A refusal shows as the page's error line. */
async function act(st: SchedulesState, ctx: SchedulesCtx, s: Schedule, a: ScheduleAct, on: HostRoute | null) {
  // A run takes what the person last picked and typed on the schedule's page.
  if (a === "run-now" && !(await settled(s, on))) {
    st.error = unsaved(s, on);
    return ctx.render();
  }
  try {
    await scheduleAct(s, a, on);
    st.error = null;
  } catch (e) {
    st.error = e instanceof Error ? e.message : String(e);
  }
  ctx.render();
}

export function schedulesPage(st: SchedulesState, ctx: SchedulesCtx): HTMLElement {
  const main = h("div", "set-main");
  const head = h("div", "set-head");
  head.append(h("div", "set-h", t("settings.tab.schedules")));
  main.append(head);
  if (!hostCan("schedules")) {
    main.append(h("div", "set-note", t("schedules.notOnHost")));
    return main;
  }
  const acts = h("div", "set-head-acts");
  acts.append(smallButton(t("schedules.add"), () => ctx.open(null), { go: true }));
  head.append(acts);
  if (st.error) {
    const e = h("div", "set-error", st.error);
    e.setAttribute("role", "alert");
    main.append(e);
  }
  main.append(listTable(st, ctx));
  return main;
}

const TONE: Record<string, string> = { succeeded: "ok", running: "run", failed: "bad", pending: "none", skipped: "none" };

/** The next run in the app's time zone: "Nov 11, 01:30". An older Host's own text otherwise. */
function nextRun(s: Schedule): string {
  const at = parseUtc(s.next_at);
  return Number.isNaN(at) ? s.next ?? "" : dateTime(at);
}

function listTable(st: SchedulesState, ctx: SchedulesCtx): HTMLElement {
  const on = pageRoute();
  const table = h("div", "set-table g-sched");
  table.setAttribute("role", "table");
  const cols = h("div", "set-row set-cols");
  for (const c of ["", t("schedules.colName"), t("schedules.colWhen"), t("schedules.colTarget"), t("schedules.colNextRun"), t("schedules.colLastRun"), ""]) cols.append(h("span", "", c));
  table.append(cols);
  for (const s of schedules) {
    const row = h("div", "set-row" + (s.paused_at ? " paused" : ""));
    row.dataset.id = s.uid;
    const lead = h("span", "c-lead");
    lead.append(h("i", "sq" + (s.paused_at ? " off" : "")));
    const words = h("span", "c-words");
    words.append(h("span", "c-words-text", whenWords(s.cron, s.when)));
    if (s.custom) words.append(h("span", "c-cron", s.cron));
    const target = h("span", "c-tgt");
    const tg = tag(targetProject(s));
    if (tg) target.append(tg);
    target.append(h("span", "", targetText(s)));
    const last = h("span", "c-last");
    if (s.last) last.append(h("i", `d ${TONE[s.last]}`), h("span", "", lastWord(s.last)));
    const end = h("span", "c-end c-acts");
    const { runNow, pause } = scheduleActs(s, on);
    const now = smallButton(runNow.label, () => void act(st, ctx, s, runNow.act, on));
    now.disabled = s.open;
    end.append(
      now,
      smallButton(pause.label, () => void act(st, ctx, s, pause.act, on)),
      smallButton(t("schedules.edit"), () => ctx.open(s.uid)),
    );
    const rm = smallButton(t("table.remove"), () => void remove(st, ctx, s, on), { icon: rune("indicators-minus"), danger: true, label: t("schedules.deleteTitle", { name: s.name }) });
    end.append(rm);
    row.append(lead, h("span", "c-name", s.name), words, target, h("span", "c-mono", s.next ? nextRun(s) : t("schedules.paused")), last, end);
    table.append(row);
  }
  return table;
}

async function remove(st: SchedulesState, ctx: SchedulesCtx, s: Schedule, on: HostRoute | null) {
  if (await confirmDelete(s)) await act(st, ctx, s, "rm", on);
}

/** Reads the schedules for the page, then redraws it. */
export async function loadSchedulesPage(ctx: SchedulesCtx) {
  await loadSchedules();
  ctx.render();
}
