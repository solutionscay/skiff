import { accepts, hostFields, invokeAt, pageRoute, routeOf, type HostRoute } from "../platform/invoke";
/**
 * The selected Host's schedules (#262, `schedules@2`), each with its newest
 * runs. Read with the ledger: a run, an edit and a pause each change the
 * ledger's stamp. Nothing here draws.
 */
import { hostCan, hostInvoke } from "../app/hostCaps";
import { render } from "../app/renderRequest";
import { dataEpoch } from "../app/dataPlane";
import type { Entry } from "./ledgerStore";

/** A run: an ordinary ledger row, its status and the agent step under it. */
export interface Run {
  row: Entry & { ref?: string | null; outcome?: string | null };
  status: "pending" | "running" | "failed" | "succeeded";
  /** The start, in the Host's local time. */
  at: string;
  kids: Entry[];
}

export interface Schedule {
  uid: string;
  name: string;
  cron: string;
  /** The When sentence in words. */
  when: string;
  /** No sentence shows the cron. */
  custom: boolean;
  command: string | null;
  timeout: number | null;
  gate: "always" | "on-fail" | "on-output" | null;
  target: "type" | "pane" | "skipper" | null;
  project: string | null;
  type: string | null;
  pane: string | null;
  owner: string | null;
  /** The prompt file in the Host's Skipper folder: `schedules/<uid>.md`. */
  prompt_file: string;
  /** The prompt's size in bytes. Null: no prompt. */
  prompt: number | null;
  paused_at: string | null;
  stop_reason?: string | null;
  /** The next run in the Host's local time, `Nov 11 01:30`. Null while paused. */
  next: string | null;
  /** The next run in UTC, for the app's time zone. Absent from an older Host. */
  next_at?: string | null;
  last: "succeeded" | "failed" | "running" | "pending" | "skipped" | null;
  /** A run is open: Run now is off. */
  open: boolean;
  runs: Run[];
}

export let schedules: Schedule[] = [];
export let scheduleGeneration = 0;
export let scheduleError: string | null = null;
let data = "";
let asked = 0;
hostFields(() => ({ schedules: [] as Schedule[], scheduleGeneration: 0, scheduleError: null as string | null, data: "", asked: 0 }),
  () => ({schedules, scheduleGeneration, scheduleError, data, asked}),
  state => { ({schedules, scheduleGeneration, scheduleError, data, asked} = state); });

/** Reads the schedules again. A Host without `schedules@2` has none. */
export async function loadSchedules() {
  if (!hostCan("schedules")) {
    if (schedules.length) {
      schedules = [];
      data = "";
      scheduleGeneration++;
      render("ledger");
    }
    return;
  }
  const route = pageRoute();
  const mine = ++asked;
  const at = dataEpoch();
  let next: Schedule[] = [];
  let err: string | null = null;
  try {
    next = await hostInvoke<Schedule[]>("schedules", "schedule_list");
  } catch (e) {
    err = String(e);
  }
  if ((route && !accepts(route)) || mine !== asked || at !== dataEpoch()) return;
  const now = JSON.stringify([next, err]);
  if (now === data) return;
  data = now;
  schedules = next;
  scheduleError = err;
  scheduleGeneration++;
  render("ledger");
}

/**
 * `skiff schedule ARGS` on the Host of `on`, then a new read. Throws the CLI's
 * line. `on` is the Host the schedule was drawn from: a change of Host while a
 * dialog or a call is open never moves the call to the new Host. A new
 * connection to the same Host is still that Host.
 */
export async function scheduleCall(args: string[], on: HostRoute | null = pageRoute()): Promise<void> {
  if (!on) return void (await hostInvoke("schedules", "schedule_call", { args }));
  const live = routeOf(on.entry);
  if (!live || live.host !== on.host || live.endpoint !== on.endpoint) throw new Error("The Host changed. The page subscribes again.");
  try {
    await invokeAt(live, "schedule_call", { args });
  } finally {
    // Another Host on screen: this one's schedules load when it comes back.
    if (pageRoute()?.entry === on.entry) await loadSchedules();
  }
}

/** The target in words: `type fix`, `pane brief`, `Skipper`, `command`. The project shows apart, as its letters. */
export function targetWords(s: Schedule, words: { skipper: (owner: string) => string; command: string; nothing: string }): string {
  if (s.target === "type") return `type ${s.type ?? ""}`;
  if (s.target === "pane") return `pane ${s.pane ?? ""}`;
  if (s.target === "skipper") return words.skipper(s.owner ?? "grand");
  return s.command ? words.command : words.nothing;
}

/** The Skipper a schedule goes to, as a face's scope: null for Admiral. Undefined: it goes to no Skipper. */
export const targetScope = (s: Schedule): string | null | undefined => (s.target !== "skipper" ? undefined : s.owner && s.owner !== "grand" ? s.owner : null);

/** The project whose letters lead the target: a project Skipper's, else the schedule's. */
export const targetProject = (s: Schedule): string | null => (s.target === "skipper" ? (s.owner && s.owner !== "grand" && !s.owner.startsWith("fleet:") ? s.owner : null) : s.project);
