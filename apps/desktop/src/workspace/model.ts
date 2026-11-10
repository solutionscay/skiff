import type { Project, SessionInfo, Worktree } from "../platform/types";
import { basename, samePath, trimSlash } from "./paths";
export { basename, samePath };

export interface Place {
  project: Project;
  worktree: Worktree;
}

function within(cwd: string, root: string): boolean {
  const c = trimSlash(cwd);
  const r = trimSlash(root);
  return c === r || c.startsWith(r === "/" ? r : r + "/");
}

/** The worktree whose path is the longest prefix of `cwd`, across all projects. */
export function locate(projects: Project[], cwd: string): Place | null {
  let best: Place | null = null;
  let len = -1;
  for (const project of projects) {
    for (const worktree of project.worktrees) {
      const n = trimSlash(worktree.path).length;
      if (n > len && within(cwd, worktree.path)) {
        best = { project, worktree };
        len = n;
      }
    }
  }
  return best;
}

export function agentName(s: SessionInfo): string {
  return s.command ? basename(s.command) : s.role;
}

/** A project or fleet Skipper: its session carries its scope, and it is not the grand Skipper. */
export function isProjectSkipper(s: SessionInfo): boolean {
  return !!s.skipper && !s.coordinator;
}

/** The fleet a scope names ("fleet:Harbor"), else null for a project's. */
export function scopeFleet(scope: string | null | undefined): string | null {
  return scope?.startsWith("fleet:") ? scope.slice(6) : null;
}

/** A scope as a person reads it: the project, or the fleet's name. */
export const scopeName = (scope: string) => scopeFleet(scope) ?? scope;

/** The Skiff agent's name as a Skipper's session carries it: its session is
 *  named "<scope> <name>" ("gesher Skipper", "Harbor Skipper"), so the name
 *  is what follows the project or fleet. A session from before that naming
 *  keeps its name whole. */
export function skipperBase(s: SessionInfo): string {
  const name = s.name || s.label || "Skipper";
  const at = s.skipper ? scopeName(s.skipper) : null;
  return at && name.startsWith(`${at} `) ? name.slice(at.length + 1) : name;
}

/** What a project or fleet Skipper shows outside its block: "Skipper · gesher",
 *  "Skipper · Harbor". Derived, never typed: the row in the tree shows the name alone. */
function skipperTitle(s: SessionInfo): string {
  return `${skipperBase(s)} · ${scopeName(s.skipper ?? "")}`;
}

/** The Skiff agent's name from Settings, for the Host being drawn; null
 *  before that Host's Settings are read. loadSkiffAgent sets it. */
let mainSkipper: () => string | null = () => "Admiral";
export const setMainSkipperName = (name: () => string | null) => void (mainSkipper = name);

/** A user or Skiff name wins. An agent label wins over its terminal title.
 *  A project Skipper shows its name and its project. The Skiff agent shows
 *  its name from Settings: its pane has no rename. */
export function taskTitle(s: SessionInfo): string {
  const main = s.coordinator ? mainSkipper() : null;
  if (main) return main;
  if (isProjectSkipper(s)) return skipperTitle(s);
  return s.name || (s.role === "agent" ? s.label || s.title : s.title || s.label) || agentName(s);
}

/** A plain folder in no git repository: no worktrees, branches or changes. */
export const isFolder = (p: Project) => p.kind === "folder";

/** A plain folder's worktree has no commit: it shows the folder's name. */
export function branchName(w: Worktree): string {
  return w.branch ?? (w.head ? "(detached)" : basename(w.path));
}

/** Finished out of sight: a result waits to be read. */
export function isUnread(s: SessionInfo): boolean {
  return s.state === "idle" && !!s.unread;
}

/** The last agent in the pane ended with an error. Ctrl+C (130) is the user's own action. */
export function agentFailed(s: SessionInfo): boolean {
  return s.state !== "done" && s.agent_exit != null && s.agent_exit !== 0 && s.agent_exit !== 130;
}

function rank(s: SessionInfo): number {
  if (isUnread(s)) return 1;
  return { waiting: 0, working: 2, idle: 3, done: 4 }[s.state];
}

/** Display order: oldest first. It never changes with state. */
export function byStart(a: SessionInfo, b: SessionInfo): number {
  return a.started_at - b.started_at || a.id.localeCompare(b.id);
}

/** Which session to focus: waiting first, then most recent output. Not for display. */
export function bySessionPriority(a: SessionInfo, b: SessionInfo): number {
  return rank(a) - rank(b) || b.last_output_at - a.last_output_at || a.id.localeCompare(b.id);
}

/**
 * Subsequence match per space-separated token. Returns -1 when a token does not
 * match. Higher is better: consecutive characters and word starts score more.
 */
export function fuzzy(query: string, text: string): number {
  const hay = text.toLowerCase();
  let total = 0;
  for (const token of query.toLowerCase().split(/\s+/).filter(Boolean)) {
    let score = 0;
    let at = -1;
    let prev = -2;
    for (const ch of token) {
      at = hay.indexOf(ch, at + 1);
      if (at < 0) return -1;
      score += 1;
      if (at === prev + 1) score += 2;
      if (at === 0 || /[\s/·._-]/.test(hay[at - 1])) score += 3;
      prev = at;
    }
    total += score;
  }
  return total;
}
