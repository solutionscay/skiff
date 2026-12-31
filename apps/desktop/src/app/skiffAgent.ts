import { hostFields } from "../platform/invoke";
import { invoke } from "../platform/invoke";
import { showError } from "../ui/alerts";
import { updateDaemon } from "./daemon";
import type { AgentInfo, DaemonStatus, SessionInfo } from "../platform/types";
import { setSkiffAgentName } from "./keys";
import { render } from "./renderRequest";
import { S, sessions, upsert } from "./state";
import { place } from "./stateQueries";
import { agentKind } from "../appearance/agentIcon";
import { keepRow } from "../workspace/selection";
import { revealSession } from "../workspace/view";
import { openSkipperWatchLog } from "../terminal/peek";
import { hostCan, hostInvoke } from "./hostCaps";
import { checkShownHost, hostName, isRemote, shownHost } from "./hosts";
import { actionDialog } from "../ui/dialogParts";
import { h } from "../ui/dom";
import { scopeName, setMainSkipperName } from "../workspace/model";
import { renamePin } from "../workspace/skipperPins";
import { renameRemoteAvatar } from "../workspace/remoteAvatars";
import { t, tn } from "../i18n";
import { clockTime } from "../i18n/time";

/** The main Skipper's name until Settings has one. skiffd's setup keeps the same default. */
export const DEFAULT_NAME = "Admiral";

/** The role word: the old default name, and the tail of a project or fleet Skipper's session name. */
const SKIPPER_WORD = "Skipper";

/** The main Skipper's name from a stored one: Admiral when none is set. */
export const mainName = (stored: string | null | undefined) => {
  const n = stored?.trim();
  return !n ? DEFAULT_NAME : n;
};

/** The row key while no Skiff agent session runs. */
export const SKIFF_AGENT_KEY = "skiff-agent";

/** `[skiff_agent]` in the selected Host's projects.toml (`skipper@1`). */
export interface SkiffAgentSettings {
  name: string | null;
  skipper_name: string | null;
  agent: string | null;
  /** The Skipper's model. Null: the agent's default. */
  model: string | null;
  /** `~/skiff-agent`, or the override in projects.toml. Null when the override is refused. */
  folder: string | null;
  /** Why the override is refused. */
  folder_error: string | null;
  /** The folder projects.toml names, refused or not. */
  configured: string;
  /** ready: a Skiff folder. missing: Skiff could not make it. other: it holds other files. */
  folder_status: "ready" | "missing" | "other" | "refused";
  continue_on_restore: boolean;
  /** The agent project and fleet Skippers start. Null: the Skipper's. */
  project_agent: string | null;
  /** Their model. Null: the agent's default. */
  project_model: string | null;
  /** The Skippers list's order, by scope. Absent or empty: tree order. */
  skippers_order?: string[];
  /** One project or fleet Skipper's own agent and model, by scope: a
   *  project's name or `fleet:<name>`. A Skipper with no row starts
   *  `project_agent`. Absent: none, also from an older Host. */
  skippers?: Record<string, { agent: string; model: string | null }>;
  /** `[skiff_agent.tasks]` in file order. */
  tasks: TaskType[];
  /** The folder of the task types' instruction files: `~/skiff-agent/types/`. */
  types: string;
}

/** One task type: Skipper starts a task of this type with this agent and model. */
export interface TaskType {
  type: string;
  agent: string;
  /** Null: the agent's default. Always null for an agent that takes its model in its command. */
  model: string | null;
  /** The saved model when the command preview omits or normalizes it. */
  saved_model?: string;
  /** The type's instruction file, there or not: `types/<type>.md` in the agent's folder. */
  file: string;
  /** The file's size in bytes. Null: none (missing, empty, or its `# <type>` line alone). */
  instructions: number | null;
  /** The command line skiffd builds. Null when the agent is gone or cannot take the file. */
  command: string | null;
  /** Why the row does not start what it says. */
  error: string | null;
}

/** One instruction file: AGENTS.md, the base of every Skipper, or the SKIPPER.md of a fleet or a project. */
type InstructionScope = { kind: "skipper" } | { kind: "fleet" | "project" | "type"; name: string };

/** A row of Settings › Skippers › Instructions. */
export interface InstructionFile {
  scope: InstructionScope;
  /** Its path in the Skiff agent's folder. */
  file: string;
  status: "none" | "template" | "edited" | "edited-template-changed";
  /** Unix ms. Null with no file. */
  modified: number | null;
  size: number | null;
}

/** The Skiff agent's folder while it is good. Skippers are always on. */
export function skiffAgentFolder(): string | null {
  return S.skiffAgent?.folder ?? null;
}

/** Reads `[skiff_agent]` again from the selected Host. loadProjects calls it, so an edit from Settings or the CLI shows at once. */
export async function loadSkiffAgent() {
  const a = await hostInvoke<SkiffAgentSettings>("skipper", "get_skiff_agent").catch(() => null);
  S.skiffAgent = a;
  setSkiffAgentName(skiffAgentName());
  setMainSkipperName(() => (S.skiffAgent ? skiffAgentName() : null));
}

export function skiffAgentName(): string {
  return mainName(S.skiffAgent?.name);
}

/** The tail of a project or fleet Skipper's session name: the name from
 *  Settings, else "Skipper" ("gesher Skipper"). skiffd names it the same. */
export function skipperWord(): string {
  return S.skiffAgent?.skipper_name?.trim() || SKIPPER_WORD;
}

/**
 * The agent the row starts: the one from Settings while it is installed and
 * on (a custom agent is on), else the first enabled one. Settings shows the same.
 */
export function skiffAgentChoice(agents: AgentInfo[] = S.agents, id = S.skiffAgent?.agent): AgentInfo | null {
  return agents.find((a) => a.id === id && a.installed && (a.enabled || a.custom)) ?? agents.find((a) => a.enabled) ?? null;
}

/**
 * The Skiff agent's session: the one skiffd marks as the coordinator. The
 * daemon keeps the mark across reloads and restores, and `skiff skipper`
 * finds the same session.
 */
export function skiffAgentSession(): SessionInfo | null {
  if (!skiffAgentFolder()) return null;
  return [...sessions.values()].find((s) => s.coordinator && s.state !== "done") ?? null;
}

/** True for the Skiff agent's session. It has no project, no splits and no rename: its name lives in Settings. */
export const isSkiffAgent = (id: string | null | undefined) => !!id && skiffAgentSession()?.id === id;

/**
 * The scope a live project or fleet Skipper coordinates, else null: a
 * project's name, or "fleet:<fleet>". skiffd marks it with its scope, and a
 * restore keeps the mark. Only the mark counts, the same as for skiffd, the
 * CLI and the fleet takeover: a session named "<project> Skipper" with no
 * mark is a plain session. A retiring one is a plain session.
 */
function skipperProject(s: SessionInfo): string | null {
  if (s.coordinator || s.state === "done" || s.retiring) return null;
  return s.skipper ?? null;
}

/** The live project and fleet Skippers: the marked ones. One counts while
 *  the Skiff agent's settings are not read yet: it runs, and its title
 *  already says so. */
export function projectSkippers(): SessionInfo[] {
  return [...sessions.values()].filter((s) => skipperProject(s) !== null);
}

/** The live Skipper of a scope: a project, or "fleet:<fleet>". */
export function projectSkipperOf(project: string): SessionInfo | null {
  return projectSkippers().find((s) => skipperProject(s) === project) ?? null;
}

/** The live fleet Skipper of `fleet`, if one runs. */
export const fleetSkipperOf = (fleet: string) => projectSkipperOf(fleetScope(fleet));

/** A fleet's scope, as its Skipper's mark and its rows' owner carry it. */
export const fleetScope = (fleet: string) => `fleet:${fleet}`;

/**
 * The scope a session carries as its mark, live or ended: "grand" for the
 * Skiff agent, else a project's name or "fleet:<fleet>", else null. A close
 * reads it for the pin, which a done or retiring Skipper also has.
 */
export function markedScope(s: SessionInfo): string | null {
  return s.coordinator ? "grand" : s.skipper ?? null;
}

/** True while a live Skipper other than `id` carries `scope`: its successor. */
export function liveSkipperBesides(scope: string, id: string): boolean {
  return [...sessions.values()].some((s) => s.id !== id && s.state !== "done" && !s.retiring && markedScope(s) === scope);
}

/** The coordinator whose session `id` is: "grand" for the Skiff agent, a scope for a project or fleet Skipper, else null. */
export function coordinatorOf(id: string | null | undefined): string | null {
  if (!id) return null;
  if (isSkiffAgent(id)) return "grand";
  const s = projectSkippers().find((s) => s.id === id);
  return s ? skipperProject(s) : null;
}

/** What `start_project_skipper` answers on this computer. */
type ProjectStart = { kind: "started"; id: string } | { kind: "daemon_older"; version: string };

/** Project menu › Start project Skipper. `skiff skipper --project` starts it in the project's folder and sends SKIPPER.md as its first message.
 *  This computer's skiffd must be new enough to mark one: an older one starts nothing, and the bar offers Update skiffd, which moves
 *  it onto this Skiff's with its sessions, then starts the project Skipper. */
export function startProjectSkipper(project: string) {
  const s = projectSkipperOf(project);
  if (s) return show(s.id);
  // A second click on a pinned row while the first one starts it.
  if (awaited === project) return;
  // A remote Host starts it there, through its skiff-host (skipper_run@1).
  const start = (): Promise<ProjectStart> => isRemote()
    ? hostInvoke<string>("skipper_run", "start_project_skipper", { project }).then((id) => ({ kind: "started", id }))
    : invoke<ProjectStart>("start_project_skipper", { project });
  void starting(project, async () => {
    const r = await start();
    if (r.kind !== "daemon_older") return r.id;
    showError(t("skiffAgent.daemonOlder", { version: r.version }), {
      label: t("skiffAgent.updateDaemon"),
      run: async () => {
        await updateDaemon();
        startProjectSkipper(project);
      },
    });
    return "";
  }).catch(showError);
}

/** The scope of a Skipper the app is starting: its session shows as soon as skiffd has it. */
let awaited: string | null = null;

/**
 * Runs `start`, and shows the new Skipper of `scope` the moment skiffd adds
 * it. The start returns only after the agent is ready and has its first
 * message, which takes seconds. A pane that ends meanwhile then gives its
 * keys to the new Skipper, not to the next row.
 */
async function starting(scope: string, start: () => Promise<string>) {
  awaited = scope;
  try {
    const id = await start();
    // Shown already when skiffd added it: the person may have moved on since.
    if (id && awaited === scope) show(id);
  } finally {
    if (awaited === scope) awaited = null;
  }
}

/** skiffd added session `s`: the Skipper the app is starting shows at once. */
export function skipperCreated(s: SessionInfo) {
  if (!awaited || s.skipper !== awaited) return;
  awaited = null;
  show(s.id);
}

/** Project Skipper sessions that a takeover hands to a fleet Skipper, and the fleet. */
let handedTo = new Map<string, string>();

/**
 * Session `id` ends. When it has the keys, they go to the fleet Skipper that
 * took this retiring project Skipper over, else null. A takeover from the app
 * names its fleet. One from a terminal is found by the project's fleet.
 */
export function heirOf(id: string, focused: boolean): string | null {
  const s = sessions.get(id);
  const named = handedTo.get(id);
  handedTo.delete(id);
  if (!focused) return null;
  const fleet = named ?? (s?.retiring ? place(s)?.project.fleet : null);
  const heir = fleet ? fleetSkipperOf(fleet)?.id : null;
  return heir && heir !== id ? heir : null;
}

function handOver(fleet: string, taken: Taken[]) {
  for (const t of taken) handedTo.set(t.session, fleet);
}

/** One project Skipper a takeover stops, as `fleet_takeover_preview` gives it. */
interface Taken {
  project: string;
  session: string;
  tasks: { uid: string; title: string }[];
  handoffs: string[];
}

/** The confirm's body: one line per project Skipper, with its open tasks by title and its hand-offs. */
function takenLines(taken: Taken[]): HTMLElement[] {
  const body = h("div", "confirm-body");
  body.append(...taken.map((sk) => h("div", "", t("skiffAgent.takenLine", {
    project: sk.project,
    tasks: tn("skiffAgent.openTasks", sk.tasks.length),
    titles: sk.tasks.length ? t("skiffAgent.takenTitles", { titles: sk.tasks.map((x) => x.title).join(", ") }) : "",
    handoffs: sk.handoffs.length ? t("skiffAgent.takenHandoffs", { handoffs: tn("skiffAgent.handoffs", sk.handoffs.length) }) : "",
  }))));
  return [body];
}

/** One confirm for a takeover. Nothing to take over asks nothing. */
function confirmTakeover(title: string, action: string, taken: Taken[]): Promise<boolean> {
  if (!taken.length) return Promise.resolve(true);
  return new Promise((resolve) => {
    let ok = false;
    actionDialog({ title, content: takenLines(taken), action, tone: "go", submit: () => void (ok = true), onClose: () => resolve(ok) });
  });
}

/** The shown Host runs fleet Skippers: this computer, or a Host whose
 *  skiff-host offers `skipper_run@2`. */
export const fleetSkippersHere = () => !isRemote() || hostCan("skipper_fleets");

/** Rename fleet…: with fleet Skippers, the Host moves the fleet's Skipper
 *  folder, rows and session too; else the projects take the new name. */
export async function renameFleetOn(old: string, name: string, members: string[]): Promise<void> {
  const host = shownHost();
  if (fleetSkippersHere()) await hostInvoke<void>("skipper_fleets", "rename_fleet", { old, new: name });
  else await hostInvoke<void>("project_config", "reorder_projects", { order: S.projects.map((x) => x.name), fleets: members.map((p) => [p, name]) });
  renamePin(host, fleetScope(old), fleetScope(name));
  renameRemoteAvatar(host, fleetScope(old), fleetScope(name));
}

/** Fleet menu › Start fleet Skipper, or Open fleet Skipper while it runs. Project Skippers in the fleet are taken over after one confirm. */
export async function startFleetSkipper(fleet: string) {
  const s = fleetSkipperOf(fleet);
  if (s) return show(s.id);
  if (awaited === fleetScope(fleet)) return;
  try {
    const taken = await hostInvoke<Taken[]>("skipper_fleets", "fleet_takeover_preview", { fleet, join: null });
    if (!(await confirmTakeover(t("skiffAgent.startFleetTitle", { fleet }), t("menu.startFleetSkipper"), taken))) return;
    handOver(fleet, taken);
    await starting(fleetScope(fleet), () => hostInvoke<string>("skipper_fleets", "start_fleet_skipper", { fleet }));
  } catch (e) {
    showError(e);
  }
}

/**
 * Add to fleet…, Move to fleet… or a drop: when `fleet` has a running fleet
 * Skipper and `project` a project Skipper, one confirm, then the takeover,
 * which also sets the fleet. False: not a takeover, the caller sets the
 * fleet itself. Null: the person cancelled.
 */
export async function joinFleet(project: string, fleet: string): Promise<boolean | null> {
  if (!fleet || !fleetSkippersHere() || !fleetSkipperOf(fleet) || !projectSkipperOf(project)) return false;
  const taken = await hostInvoke<Taken[]>("skipper_fleets", "fleet_takeover_preview", { fleet, join: project });
  if (!taken.length) return false;
  if (!(await confirmTakeover(t("skiffAgent.joinTitle", { project, fleet }), t("skiffAgent.joinAction"), taken))) return null;
  handOver(fleet, taken);
  await hostInvoke("skipper_fleets", "fleet_takeover", { fleet, join: project });
  const s = fleetSkipperOf(fleet);
  if (s) show(s.id);
  return true;
}

/** What `open_skiff_agent` answers. */
interface Opened {
  session: SessionInfo;
  created: boolean;
  typed: boolean;
  /** Why its watcher did not start. */
  watch_error: string | null;
}

/**
 * `open_skiff_agent`: This Mac's skiffd, or a remote Host's `skiff-host`,
 * which starts Skipper and its watcher there (`skipper_run@1`).
 */
function openCall(restore: number | null): Promise<Opened | null> {
  if (isRemote()) return hostInvoke<Opened | null>("skipper_run", "open_skiff_agent", { restore });
  return invoke<Opened | null>("open_skiff_agent", { restore });
}

/**
 * The row and the key: show the Skiff agent's pane, or start it. skiffd finds
 * or starts it in one guarded step, so two quick opens start one. A pane that
 * is a bare shell gets its agent again. On a remote Host the row says first
 * that Skipper does not run there, and Start Skipper starts it on that Host.
 */
export function openSkiffAgent() {
  if (!skiffAgentFolder()) return;
  const s = skiffAgentSession();
  if (s) show(s.id);
  if (s && agentKind(s) !== "shell") return;
  if (!s && !skiffAgentChoice()) return showError(t("skiffAgent.noAgent"));
  if (isRemote() && !hostCan("skipper_run")) {
    if (!s) showError(t("skiffAgent.hostTooOld", { host: hostName(), name: skiffAgentName() }), { label: t("skiffAgent.updateSkiff"), run: async () => checkShownHost() });
    return;
  }
  if (isRemote() && !s) {
    showError(t("skiffAgent.notOnHost", { name: skiffAgentName(), host: hostName() }), { label: t("cmd.startSkiffAgent", { name: skiffAgentName() }), run: async () => start(null) });
    return;
  }
  start(s);
}

/**
 * Starts the Skiff agent of the shown Host with no question, on a remote Host
 * too: the click on its pinned row asked for it. The Host picks the agent and
 * says why when it has none.
 */
export function startSkiffAgent() {
  start(skiffAgentSession());
}

/** Starts the Skiff agent, or gives its bare shell the agent again, and shows its pane. */
function start(s: SessionInfo | null) {
  openCall(null)
    .then((o) => {
      if (!o) return;
      noteAsk(o.session.id, o.watch_error);
      upsert(o.session);
      if (o.session.id !== s?.id) show(o.session.id);
    })
    .catch(showError);
}

function show(id: string) {
  revealSession(id);
  requestAnimationFrame(() => keepRow(id));
}

/** When the app last asked for a watcher, so a render does not ask each time. */
let watchAsked = { id: "", at: 0 };

/** Why the last start of the watcher failed. `null`: it did not fail. */
let startError: string | null = null;

/** The daemon's protocol, and when the app last connected to it. */
let daemon = { protocol: null as number | null, at: 0 };

/** A watcher has this long to register after a start or a connect. */
const WATCH_GRACE = 5_000;

/** Re-renders once the grace ends, so a watcher that did not register shows. */
let graceTimer = 0;
function graceRender() {
  clearTimeout(graceTimer);
  graceTimer = window.setTimeout(() => render("watcher"), WATCH_GRACE + 100);
}

/** setDaemon calls it on each status: the protocol, and a new grace after a connect. */
export function noteDaemon(status: DaemonStatus) {
  daemon.protocol = status.protocol ?? null;
  if (status.connected) daemon.at = Date.now();
  graceRender();
}

function noteAsk(id: string, error: string | null) {
  watchAsked = { id, at: Date.now() };
  startError = error;
  graceRender();
}

/** The waits before each try to bring back a failed or missing watcher. After the last, the rows show Watcher failed. */
const RETRY_WAITS = [5_000, 15_000, 45_000];

/** For each Skipper whose watcher is failed or missing: the tries so far, and when the next one may run. */
let retries = new Map<string, { tries: number; next: number }>();
let retryTimer = 0;

/** True after Skiff's own tries to bring back this Skipper's watcher failed. */
function gaveUp(id: string): boolean {
  const r = retries.get(id);
  return !!r && r.tries >= RETRY_WAITS.length && Date.now() >= r.next;
}

/** True after Skiff's own tries for the Skiff agent's watcher failed: the 30 s asks stop. */
const watchGaveUp = () => {
  const s = skiffAgentSession();
  return !!s && gaveUp(s.id);
};

/**
 * Starts `skiff watch` for the Skiff agent's session: on start, and again after
 * an app restart or a daemon restart. The backend starts none while one runs,
 * so this asks again now and then. `now` skips the 30 s wait and shows a failure.
 */
function watch(id: string, now = false) {
  // A remote Host's skiff-host keeps its own watcher: this app asks there only for Start watcher.
  if (isRemote() && !now) return;
  if (!now && ((watchAsked.id === id && Date.now() - watchAsked.at < 30_000) || watchGaveUp())) return;
  noteAsk(id, startError);
  const ask = isRemote() ? hostInvoke<boolean>("skipper_run", "start_skiff_watch", { session: id }) : invoke<boolean>("start_skiff_watch", { session: id });
  settle(ask, now);
}

function settle(ask: Promise<unknown>, now: boolean) {
  ask
    .then(() => {
      if (startError === null) return;
      startError = null;
      render("watcher");
    })
    .catch((e) => {
      startError = String(e);
      render("watcher");
      if (now) showError(e);
      else console.error(e);
    });
}

/**
 * Brings back a failed or missing watcher by itself: a few tries, each after
 * a longer wait. On a remote Host, its skiff-host does this, and the tries only
 * wait. One watcher follows every Skipper, so one call serves every
 * Skipper that is due. A missing one is started; a failed one is stopped and
 * started again. A watcher that runs clean ends the fault. Runs on each render.
 */
function heal(admiral: SessionInfo | null) {
  const at = Date.now();
  const due: string[] = [];
  let restart = false;
  const seen = new Set<string>();
  for (const s of [...(admiral ? [admiral] : []), ...projectSkippers()]) {
    const state = s === admiral ? skiffWatch(s).state : projectWatch(s).state;
    if (state !== "failed" && state !== "missing") continue;
    // A hold is the pane's state, such as a draft in it: the watcher works,
    // and a restart cannot end it. Restarting it each time the hold came back
    // replaced the watcher every minute.
    if (state === "failed" && s.watch?.failure?.kind === "held") continue;
    seen.add(s.id);
    const r = retries.get(s.id) ?? { tries: 0, next: at + RETRY_WAITS[0] };
    retries.set(s.id, r);
    if (r.tries >= RETRY_WAITS.length || at < r.next) continue;
    r.tries++;
    r.next = at + (RETRY_WAITS[r.tries] ?? RETRY_WAITS[RETRY_WAITS.length - 1]);
    due.push(s.id);
    if (state === "failed") restart = true;
  }
  for (const id of [...retries.keys()]) if (!seen.has(id)) retries.delete(id);
  const next = Math.min(...[...retries.values()].filter((r) => r.next > at).map((r) => r.next));
  if (Number.isFinite(next)) {
    clearTimeout(retryTimer);
    retryTimer = window.setTimeout(() => render("watcher"), next - at + 100);
  }
  // A remote Host's skiff-host keeps its own watcher: there the tries only wait, and Restart watcher asks.
  if (!due.length || isRemote()) return;
  const target = admiral?.id ?? due[0];
  noteAsk(target, startError);
  settle(restartCall(target, restart), false);
}

/** Asks for a watcher. `restart` stops a running one first: only on this Mac. A remote Host only starts a missing one. */
function restartCall(id: string, restart: boolean): Promise<unknown> {
  if (isRemote()) return hostInvoke<boolean>("skipper_run", "start_skiff_watch", { session: id });
  return invoke<boolean>(restart ? "restart_skiff_watch" : "start_skiff_watch", { session: id });
}

/** The row menu's Start watcher. */
export function startSkiffWatch() {
  const s = skiffAgentSession();
  if (s) watch(s.id, true);
}

/** The row menu's Restart watcher, after Skiff's own tries failed. `id`: the row's Skipper, used when no Skiff agent runs. */
export function restartWatch(id: string) {
  const session = skiffAgentSession()?.id ?? id;
  for (const r of retries.values()) {
    r.tries = 0;
    r.next = Date.now() + RETRY_WAITS[0];
  }
  noteAsk(session, null);
  settle(restartCall(session, true), true);
  render("watcher");
}

/** The row menu's Open watch log in the page's Host-file viewer. */
export function openWatchLog() {
  openSkipperWatchLog();
}

/**
 * Whether `skiff watch` runs for the Skiff agent's session:
 * - runs: a watcher registered and reports no failure.
 * - failed: a registered watcher reports a failure.
 * - missing: none registered, past the grace.
 * - starting: none registered, within the grace after a connect or a start.
 * - unknown: skiffd is older than protocol 27, or the session is not live.
 */
export type WatchState = "runs" | "failed" | "missing" | "starting" | "unknown";

function watchMark(s: SessionInfo | null, protocol: number | null, lastAsk: number, now: number): WatchState {
  if (!s || s.state === "done" || protocol === null || protocol < 27) return "unknown";
  if (s.watch) return s.watch.failure ? "failed" : "runs";
  return now - lastAsk < WATCH_GRACE ? "starting" : "missing";
}

/** The time of day: "14:05". */
const clock = (ms: number) => clockTime(ms);

/** The tooltip text for a state. Empty for starting and unknown. */
export function watchText(state: WatchState, s: SessionInfo, name: string, error: string | null): string {
  if (s.watch?.overdue) return tn("notify.overdue", s.watch.overdue.count);
  const f = s.watch?.failure;
  switch (state) {
    case "runs":
      return t("skiffAgent.watchRuns", { name, time: clock(s.watch!.since) });
    case "missing":
      if (isRemote()) return error ? t("skiffAgent.watchMissingRemoteError", { name, host: hostName(), error }) : t("skiffAgent.watchMissingRemote", { name, host: hostName() });
      return error ? t("skiffAgent.watchMissingError", { name, error }) : t("skiffAgent.watchMissing", { name });
    case "failed":
      if (f?.kind === "held") return t("skiffAgent.watchHeld", { name, time: clock(f.at), message: f.message });
      return f?.kind === "ledger"
        ? t("skiffAgent.watchLedger", { message: f.message })
        : t("skiffAgent.watchLine", { time: clock(f?.at ?? 0), name });
    default:
      return "";
  }
}

/** When this app first saw a remote Host's Skiff agent session. Its watcher is that Host's: the grace runs from here. */
let remoteSeen = { id: "", at: 0 };

/** The Skiff agent's watcher state now, and its tooltip text. */
export function skiffWatch(s: SessionInfo): { state: WatchState; text: string } {
  const now = Date.now();
  let asked: number;
  if (isRemote()) {
    // Nothing is asked for there: the grace runs from the first sight of the
    // session, or the last connect, and the render after it shows missing.
    if (remoteSeen.id !== s.id) {
      remoteSeen = { id: s.id, at: now };
      graceRender();
    }
    asked = remoteSeen.at;
  } else {
    // A session not asked for yet is asked on this render.
    asked = watchAsked.id === s.id ? watchAsked.at : now;
  }
  const state = watchMark(s, daemon.protocol, Math.max(daemon.at, asked), now);
  return { state, text: watchText(state, s, skiffAgentName(), startError) };
}

/** A project Skipper's watcher state, from its own registration: the
 *  watcher registers on each Skipper it follows. The app starts no watcher
 *  for a project Skipper on its own (`skiff skipper --project` does, and the
 *  Skiff agent's watcher follows every Skipper), so none registered is
 *  unknown here, not missing. */
export function projectWatch(s: SessionInfo): { state: WatchState; text: string } {
  const state: WatchState = s.state === "done" || !s.watch ? "unknown" : s.watch.failure ? "failed" : "runs";
  return { state, text: watchText(state, s, projectSkipperName(s), null) };
}

/**
 * The row shows Watcher failed: the watcher is failed or missing, and Skiff's
 * own tries to bring it back failed.
 */
export function watcherFailed(s: SessionInfo): boolean {
  const admiral = isSkiffAgent(s.id);
  const state = admiral ? skiffWatch(s).state : projectWatch(s).state;
  if (state !== "failed" && state !== "missing") return false;
  return gaveUp(s.id);
}

/** Restart watcher fits here: this Mac, or a Host that runs Skipper. */
export const canRestartWatch = () => !isRemote() || hostCan("skipper_run");

/** A project or fleet Skipper's session name: its project or fleet, then the Skipper word ("gesher Skipper", "Harbor Skipper"). */
function projectSkipperName(s: SessionInfo): string {
  return `${scopeName(s.skipper ?? "")} ${skipperWord()}`;
}

/** Restored panes Skiff already asked skiffd to continue. Once each. */
let continued = new Set<string>();

/**
 * Runs on each render. A restored Skiff agent pane continues the last
 * conversation in its folder when Settings says so. Only this pane: every
 * other pane restores as a shell and the user picks. A custom agent has no
 * continue line. The running session takes the name from Settings.
 */
export function syncSkiffAgent() {
  // Not read yet: the default name is not a rename.
  if (!S.skiffAgent) return;
  const s = skiffAgentSession();
  const name = skiffAgentName();
  const word = skipperWord();
  // Its name lives in Settings and its pane has no rename. A session with
  // another name (a change in Settings, or an old "Skipper" kept by a
  // restore) takes the Settings name. One rename runs at a time for each
  // session generation. When it ends, the name in Settings is read again;
  // one that did not take goes again after RENAME_RETRY, on its own.
  if (s) {
    const gen = `${s.id}@${s.started_at}`;
    if (renamed.gen !== gen) renamed = { gen, name: "", at: 0, busy: false };
    const now = Date.now();
    if (!renamed.busy && s.name !== name && (renamed.name !== name || now - renamed.at >= RENAME_RETRY)) {
      const ask = renamed;
      Object.assign(ask, { name, at: now, busy: true });
      rename(s.id, name).then(
        () => {
          ask.busy = false;
          // Settings changed while it ran: the next render asks for the new name.
          if (renamed === ask && skiffAgentName() !== name) render();
        },
        (e) => {
          ask.busy = false;
          console.error(e);
          window.setTimeout(() => renamed === ask && render(), RENAME_RETRY);
        },
      );
    }
  }
  // Each project Skipper takes its own word ("gesher Skipper") after a change in Settings.
  if (shownWord !== null && shownWord !== word) {
    for (const p of projectSkippers()) {
      if (p.name !== projectSkipperName(p)) rename(p.id, projectSkipperName(p)).catch(console.error);
    }
  }
  shownWord = word;
  heal(s);
  if (!s) return;
  watch(s.id);
  if ((isRemote() && !hostCan("skipper_run")) || !S.skiffAgent.continue_on_restore || !s.resume || continued.has(s.id) || agentKind(s) !== "shell") return;
  continued.add(s.id);
  // skiffd types the continue line, the same as for `skiff skipper`. Refused
  // when the person typed in the pane first: their line stays theirs.
  openCall(s.input_gen ?? 0).catch(showError);
}

/** The word the last render saw, so a change from Settings shows. */
let shownWord: string | null = null;
/** The Skiff agent session generation's rename: the name asked, when, and whether it runs. A rename does not go again on each render. */
let renamed = { gen: "", name: "", at: 0, busy: false };
/** A rename that did not take goes again after this many ms. */
const RENAME_RETRY = 30_000;

hostFields(() => ({ renamed: { gen: "", name: "", at: 0, busy: false }, shownWord: null as string | null, awaited: null as string | null, continued: new Set<string>(), retries: new Map<string,{tries:number;next:number}>(), handedTo: new Map<string,string>(), startError: null as string | null, remoteSeen: {id:"",at:0}, watchAsked: {id:"",at:0}, daemon: {protocol:null as number | null,at:0} }), () => ({ renamed, shownWord, awaited, continued, retries, handedTo, startError, remoteSeen, watchAsked, daemon }),
  (f) => { ({ renamed, shownWord, awaited, continued, retries, handedTo, startError, remoteSeen, watchAsked, daemon } = f); });

function rename(id: string, name: string): Promise<void> {
  return hostInvoke<SessionInfo>("session_lifecycle", "rename_session", { session: id, name }).then((info) => {
    const s = sessions.get(id);
    if (s) s.name = info.name;
    render();
  });
}
