/**
 * What the person does to a schedule: Run now, Pause, Resume, Delete, a change
 * and a new one. The
 * Schedules pane and Settings › Schedules both use it. A call names the
 * schedule by its uid, so a rename cannot send it to another one, and goes to
 * the Host the schedule was drawn from. One call runs for a schedule at a time.
 */
import type { HostRoute } from "../platform/invoke";
import { render } from "../app/renderRequest";
import { t } from "../i18n";
import { confirmAction } from "../ui/confirm";
import { scheduleCall, type Schedule } from "./scheduleStore";
import { runFault } from "./scheduleTarget";

/** A command of `skiff schedule` that takes only the schedule. */
export type ScheduleAct = "run-now" | "pause" | "resume" | "rm";

/** The schedules with a call open, and each Host's last failure in the pane. */
const running = new Set<string>();
const failed = new Map<number | undefined, { uid: string; text: string }>();
/** Moves with each start, end and failure, so the pane draws again. */
export let scheduleActGeneration = 0;

const key = (s: Schedule, on: HostRoute | null) => `${on?.entry ?? ""} ${s.uid}`;
const changed = () => {
  scheduleActGeneration++;
  render("ledger");
};

/** The CLI's line for the last action, when it failed on this schedule. */
export function scheduleFailure(s: Schedule, on: HostRoute | null): string | null {
  const f = failed.get(on?.entry);
  return f?.uid === s.uid ? f.text : null;
}

/** The words of each action, and whether it is off now. */
export function scheduleActs(s: Schedule, on: HostRoute | null) {
  const busy = running.has(key(s, on));
  return {
    runNow: { act: "run-now" as const, label: t("schedules.runNow"), off: busy || s.open },
    pause: { act: s.paused_at ? ("resume" as const) : ("pause" as const), label: t(s.paused_at ? "schedules.resume" : "schedules.pause"), off: busy },
    remove: { act: "rm" as const, label: t("schedules.deleteDots"), off: busy },
  };
}

/** Runs one action on the schedule's own Host. False: a call for it is open, and nothing ran. Throws the CLI's line, or for Run now why the fresh pane cannot start. */
export async function scheduleAct(s: Schedule, act: ScheduleAct, on: HostRoute | null): Promise<boolean> {
  const k = key(s, on);
  if (running.has(k)) return false;
  running.add(k);
  failed.delete(on?.entry);
  changed();
  try {
    const fault = act === "run-now" ? await runFault(s.uid, on) : null;
    if (fault) throw new Error(fault);
    await scheduleCall([act, s.uid], on);
    return true;
  } finally {
    running.delete(k);
    changed();
  }
}

/** The same from the pane: a failure stays by its schedule until the next action. True: it ran. */
export async function actInPane(s: Schedule, act: ScheduleAct, on: HostRoute | null): Promise<boolean> {
  try {
    return await scheduleAct(s, act, on);
  } catch (e) {
    failed.set(on?.entry, { uid: s.uid, text: e instanceof Error ? e.message : String(e) });
    changed();
    return false;
  }
}

export const confirmDelete = (s: Schedule) => confirmAction({ title: t("schedules.deleteTitle", { name: s.name }), body: t("schedules.deleteBody"), action: t("schedules.delete") });

/** Changes only the fields that `flags` name: `skiff schedule edit` keeps the others. */
export async function editSchedule(s: Schedule, flags: string[], on: HostRoute | null) {
  await scheduleCall(["edit", s.uid, ...flags], on);
  // A new target: what kept the old one from its run is over.
  if (flags.includes("--to") && failed.get(on?.entry)?.uid === s.uid) {
    failed.delete(on?.entry);
    changed();
  }
}

/** The flag of a task's text. One word with its value, so text can start with "-". The line break keeps a lone "-" from reading stdin. */
export const textFlag = (text: string) => `--text=${text}\n`;

/** Makes a schedule. `target`: the flags that say who gets its task. Its text goes in the same call: no run starts without it. */
export const addSchedule = (d: { name: string; cron: string; target: string[]; text?: string }, on: HostRoute | null) =>
  scheduleCall(["add", d.name, "--cron", d.cron, ...d.target, ...(d.text === undefined ? [] : [textFlag(d.text)])], on);
