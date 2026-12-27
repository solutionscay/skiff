/**
 * Who gets a schedule's task, and what keeps that target from its run. The
 * page asks with the lists it has. Run now asks the Host again.
 */
import { S } from "../app/state";
import type { SkiffAgentSettings, TaskType } from "../app/skiffAgent";
import { t } from "../i18n";
import { invokeAt, pageRoute, routeOf, type HostRoute } from "../platform/invoke";
import type { AgentInfo, Project } from "../platform/types";
import type { Schedule } from "./scheduleStore";

/** A Skipper by its owner key, or a new session of a task type in a project. "" in either: not picked yet. */
export type Target = { to: "skipper"; owner: string } | { to: "type"; project: string; type: string };

/** What a Host has. Null: not read, so it says nothing about a target. */
interface Inventory {
  projects: Project[] | null;
  tasks: TaskType[] | null;
  agents: AgentInfo[] | null;
}

/** The lists on the page. Its agents can be old, so only Run now asks for them. */
const onPage = (): Inventory => ({
  projects: S.dataState === "ready" ? [...S.projects, ...S.closedProjects] : null,
  tasks: S.skiffAgent?.tasks ?? null,
  agents: null,
});

/** What keeps a target from its run. `missing`: the person did not pick it yet. */
export function targetFaults(x: Target, has: Inventory = onPage()): { text: string; missing: boolean }[] {
  if (x.to === "skipper") return [];
  const out: { text: string; missing: boolean }[] = [];
  const bad = (text: string) => out.push({ text, missing: false });
  const project = has.projects?.find((p) => p.name === x.project);
  if (!x.project) out.push({ text: t("schedules.chooseProject"), missing: true });
  else if (has.projects && !project) bad(t("schedules.projectGone", { name: x.project }));
  else if (project?.error_kind === "missing" || project?.error_kind === "not_folder") bad(t("schedules.folderGone", { name: x.project }));
  const type = has.tasks?.find((y) => y.type === x.type);
  if (!x.type) out.push({ text: t("schedules.chooseType"), missing: true });
  else if (has.tasks && !type) bad(t("schedules.typeGone", { name: x.type }));
  // A type can have a note in `error` and still start. One with no command starts nothing.
  else if (type && type.command === null) bad(t("schedules.typeBroken", { name: x.type, why: type.error ?? "" }).trim());
  else if (type && has.agents?.find((a) => a.id === type.agent)?.installed === false) bad(t("schedules.agentGone", { name: x.type, agent: type.agent }));
  return out;
}

/**
 * Why a run of the schedule cannot start its fresh pane, from the Host's own
 * lists as they are now. Null: nothing is wrong, or the Host did not answer,
 * and then `skiff schedule` decides.
 */
export async function runFault(uid: string, on: HostRoute | null): Promise<string | null> {
  const from = on ?? pageRoute();
  const live = from && routeOf(from.entry);
  if (!live || live.host !== from.host || live.endpoint !== from.endpoint) return null;
  const read = <T>(cmd: string) => invokeAt<T>(live, cmd).catch(() => null);
  const s = (await read<Schedule[]>("schedule_list"))?.find((x) => x.uid === uid);
  if (s?.target !== "type") return null;
  const [projects, agent, agents] = await Promise.all([read<Project[]>("list_projects"), read<SkiffAgentSettings>("get_skiff_agent"), read<AgentInfo[]>("list_agents")]);
  return targetFaults({ to: "type", project: s.project ?? "", type: s.type ?? "" }, { projects, tasks: agent?.tasks ?? null, agents }).map((x) => x.text).join(" ") || null;
}
