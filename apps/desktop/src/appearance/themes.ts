import { DEFAULT_THEME, isLight, mix, readable } from "./colors";
/** Terminal and app themes. */
import { applyAppTheme } from "./appTheme";
import { GLASS_CONTRAST, glassFor, glassGray, glassOn, glassText, paneGlass, setGlass } from "./glass";
import { sessionsOf } from "../workspace/layout";
import { shows } from "../workspace/profile";

import { scopeFleet, taskTitle } from "../workspace/model";
import { pickTheme } from "./themeCards";
import type { Group, Project, SessionInfo, TerminalTheme } from "../platform/types";
import { accepts, hostStore, invoke, invokeAt, pageRoute, routeOf, withinHost, type InvokeArgs } from "../platform/invoke";
import { showError } from "../ui/alerts";
import { render } from "../app/renderRequest";
import { S, sessions } from "../app/state";
import { currentProject, place } from "../app/stateQueries";
import { panes, type Pane } from "../terminal/terminalState";
import { skiffAgentSession } from "../app/skiffAgent";
import { t } from "../i18n";
import { hostInvoke } from "../app/hostCaps";

const knownTheme = (id: string | null) => (S.themes.some((t) => t.id === id) ? id! : DEFAULT_THEME);

export async function loadThemes() {
  const list = await invoke<TerminalTheme[]>("list_themes").catch(() => S.themes);
  S.themes = list.map((t) => ({ ...t, source: t.source === "file" ? "file" : "built-in" }));
  // Skipper faces drawn before the themes came in take their colors now.
  render("themes");
}

/**
 * Projects with a `theme` in projects.toml: name to theme id. Each Host has its
 * own, also while another one is on screen: two Hosts can have a project of one name.
 */
let projectThemes: Map<string, string>;
hostStore(() => new Map<string, string>(), (store) => { projectThemes = store; });

/** Each project's own theme, from the bound Host's rows. Called with every project read, on screen or not. */
export function projectThemesFrom(list: Project[]) {
  projectThemes.clear();
  for (const p of list) if (p.theme) projectThemes.set(p.name, p.theme);
}

/** The project's own theme id, or null when it follows the app. */
const projectTheme = (p: Project) => projectThemes.get(p.name) ?? null;

/** A project's theme, else the app theme; Ultraviolet if neither is set. */
function themeFor(p: Project | null | undefined): string {
  return knownTheme((p && projectThemes.get(p.name)) || S.appTheme);
}

/** The theme a project's part of the app takes: its own, else the app's. `null`: the app's. */
export function appThemeOf(p: Project | null): TerminalTheme | null {
  const id = themeFor(p);
  return S.themes.find((t) => t.id === id) ?? null;
}

/** A terminal's theme: its own, else its project's, else the app's. */
export function themeIdFor(s: SessionInfo | undefined): string {
  return s?.theme ? knownTheme(s.theme) : themeFor(s && place(s)?.project);
}

let appliedApp: string | undefined;
/** The app theme and the level of the glass, as applied. */
let appliedKey = "";

/** The one pane on screen when it is the Skiff agent's or a fleet Skipper's: a session in no project. */
function noProject(): SessionInfo | undefined {
  if (S.activeGroup || !S.single) return undefined;
  const s = sessions.get(S.single);
  return s && (s.id === skiffAgentSession()?.id || scopeFleet(s.skipper) !== null) ? s : undefined;
}

/**
 * The app's own colors: sidebar, top bar, panels. The selected project's theme
 * wins. The Skiff agent and a fleet Skipper have no project row to select:
 * while one's pane is on screen, the app takes its terminal's theme, its
 * session theme else the app theme. Settings is app scope: while it shows,
 * the app wears the app theme, so a pick there shows at once.
 */
export function applyApp() {
  const want = S.settingsShown ? knownTheme(S.appTheme)
    : noProject() ? themeIdFor(noProject()!) : themeFor(currentProject());
  const theme = S.themes.find((t) => t.id === want) ?? null;
  const key = `${want} ${glassFor(S.glass, theme)}`;
  if (key === appliedKey) return;
  appliedKey = key;
  appliedApp = want;
  const glassChanged = setGlass(glassFor(S.glass, theme), theme);
  applyAppTheme(theme);
  if (glassChanged) glassPanes();
}

/**
 * The terminals follow the glass once it stands still: each step builds their
 * letters again. While the control moves, Settings covers them.
 */
let panesTimer: ReturnType<typeof setTimeout> | undefined;
let paneGlassKey = "";
function glassPanes() {
  clearTimeout(panesTimer);
  panesTimer = setTimeout(() => {
    paneGlassKey = appliedKey;
    applyThemes();
  }, paneGlassKey ? 120 : 0);
}

/**
 * The themes that replace the app theme on screen when Settings closes: the
 * selected project's own, and the focused session's own. Each names its scope.
 */
export function themeOverrides(): { id: string; label: string }[] {
  const out: { id: string; label: string }[] = [];
  const app = knownTheme(S.appTheme);
  const p = currentProject();
  const own = p && projectThemes.get(p.name);
  if (own && knownTheme(own) !== app) out.push({ id: knownTheme(own), label: t("theme.scopeProject", { name: p!.name }) });
  const s = S.focused ? sessions.get(S.focused) : undefined;
  if (s?.theme && knownTheme(s.theme) !== app) out.push({ id: knownTheme(s.theme), label: t("theme.scopeSession", { name: taskTitle(s) }) });
  return out;
}

/** Clear overrides in the active workspace, continuing past individual refusals. */
export async function resetHostThemes(): Promise<number> {
  const route = pageRoute();
  const projects = [...S.projects, ...S.closedProjects].filter(shows);
  const projectNames = new Set(projects.map((p) => p.name));
  const targets = [...sessions.values()].filter((s) => {
    const project = place(s)?.project;
    return !!s.theme && (!project || projectNames.has(project.name));
  });
  let cleared = 0;
  let failedSessions = 0;
  const checkRoute = () => {
    if (!accepts(route)) throw new Error("The Host changed. The page subscribes again.");
  };
  try {
    checkRoute();
    for (const project of projects) {
      if (!projectThemes.has(project.name)) continue;
      checkRoute();
      try {
        await hostInvoke("project_config", "set_project_theme", { project: project.name, theme: null }, route?.host ?? undefined);
      } catch {
        checkRoute();
        continue;
      }
      checkRoute();
      projectThemes.delete(project.name);
      project.theme = null;
      cleared++;
    }
    for (const session of targets) {
      checkRoute();
      try {
        await hostInvoke("session_lifecycle", "set_session_theme", { session: session.id, theme: null }, route?.host ?? undefined);
      } catch {
        checkRoute();
        failedSessions++;
        continue;
      }
      checkRoute();
      session.theme = null;
      cleared++;
    }
    if (failedSessions && !cleared) throw new Error(t("settings.themeApplyFailed"));
    return cleared;
  } finally {
    if (accepts(route)) {
      applyThemes();
      applyApp();
      render();
    }
  }
}

/** The theme id the app colors come from. Icons are inked against it. */
export const appliedTheme = () => appliedApp;

export function xtermTheme(t: TerminalTheme) {
  const [black, red, green, yellow, blue, magenta, cyan, white, brightBlack, brightRed, brightGreen, brightYellow, brightBlue, brightMagenta, brightCyan, brightWhite] = t.palette;
  return {
    foreground: isLight(t.background) ? readable(t.foreground, [t.background], 7) : t.foreground,
    background: t.background,
    cursor: t.cursor ?? t.foreground,
    cursorAccent: t.cursor_foreground,
    selectionBackground: t.selection ?? mix(t.background, t.foreground, 0.25),
    selectionForeground: t.selection_foreground ?? (isLight(t.background) ? readable(t.foreground, [t.selection ?? mix(t.background, t.foreground, 0.25)], 4.5) : undefined),
    black, red, green, yellow, blue, magenta, cyan, white,
    brightBlack, brightRed, brightGreen, brightYellow, brightBlue, brightMagenta, brightCyan, brightWhite,
  };
}

/** Give every open terminal its project's theme. Only changed panes repaint. */
export function applyThemes() {
  for (const [id, pane] of panes) {
    applyPaneTheme(id, pane);
  }
}

/** Set the first theme before xterm opens and builds its DOM rows. */
export function applyPaneTheme(id: string, pane: Pane) {
  const want = themeIdFor(sessions.get(id));
  const key = `${want} ${paneGlassKey}`;
  if (pane.theme === key) return;
  const t = S.themes.find((x) => x.id === want) ?? S.themes.find((x) => x.id === DEFAULT_THEME);
  if (!t) return;
  pane.theme = key;
  if (glassOn() || pane.term.options.allowTransparency) return glassPane(pane, t);
  pane.term.options.theme = xtermTheme(t);
  // xterm halves this target for ANSI dim text, which light themes use often.
  pane.term.options.minimumContrastRatio = isLight(t.background) ? 7 : 1;
  pane.el.style.background = t.background;
  pane.el.style.colorScheme = isLight(t.background) ? "light" : "dark";
}

/** The pane's ground lets the glass through, and its text stays solid: the terminal itself has no ground. */
function glassPane(pane: Pane, t: TerminalTheme) {
  const on = glassOn();
  const light = isLight(t.background);
  const theme = xtermTheme(t);
  const { fill, ground } = on ? paneGlass(t) : { fill: t.background, ground: t.background };
  if (on) {
    // The color still counts, for the contrast. Only its strength is 0.
    theme.background = `${ground}00`;
    theme.foreground = glassText(theme.foreground, ground);
    theme.brightBlack = glassGray(theme.brightBlack, ground);
  }
  pane.term.options.allowTransparency = on;
  pane.term.options.minimumContrastRatio = light ? 7 : on ? GLASS_CONTRAST : 1;
  pane.term.options.theme = theme;
  pane.el.style.background = fill;
  pane.el.style.colorScheme = light ? "light" : "dark";
}

/**
 * The Host on screen when a theme dialog opens. Its pick stays that Host's if
 * another one comes on screen meanwhile. `on` reads and changes its state, `send` writes there.
 */
function dialogHost() {
  const route = pageRoute();
  const on = <T>(run: () => T): T => (route ? withinHost(route, run) : run());
  const send = (cap: "session_lifecycle" | "project_config", cmd: string, args: InvokeArgs) =>
    void (route && pageRoute()?.entry !== route.entry ? invokeAt(routeOf(route.entry) ?? route, cmd, args) : hostInvoke(cap, cmd, args)).catch(showError);
  return { on, send };
}

/** Right-click a terminal, Session theme: this terminal only. */
export async function sessionThemeMenu(s: SessionInfo) {
  const host = dialogHost();
  await loadThemes();
  const app = S.themes.find((t) => t.id === host.on(() => themeFor(place(s)?.project)));
  pickTheme(t("theme.sessionTitle", { name: taskTitle(s) }), t("theme.sessionScope"), S.themes, {
    active: s.theme,
    reload: async () => { await loadThemes(); return S.themes; },
    none: { label: t("theme.sameAsProject"), theme: app },
    pick: (id) => {
      const live = host.on(() => sessions.get(s.id));
      if (!live) return;
      live.theme = id;
      applyThemes();
      applyApp();
      render();
      host.send("session_lifecycle", "set_session_theme", { session: s.id, theme: id });
    },
  });
}

/** Right-click a group, Group theme: every terminal in it. */
export async function groupThemeMenu(g: Group) {
  const host = dialogHost();
  await loadThemes();
  const ids = sessionsOf(g.layout);
  const members = host.on(() => ids.map((id) => sessions.get(id)).filter((s): s is SessionInfo => !!s));
  const first = members[0]?.theme ?? null;
  const shared = members.every((s) => s.theme === first) ? first : null;
  const app = S.themes.find((t) => t.id === host.on(() => themeFor(members[0] && place(members[0])?.project)));
  pickTheme(t("theme.groupTitle", { name: g.name }), t("theme.groupScope"), S.themes, {
    active: shared,
    reload: async () => { await loadThemes(); return S.themes; },
    none: { label: t("theme.sameAsProject"), theme: app },
    pick: (id) => {
      // Look sessions up now: one may have ended while the picker was open.
      for (const sid of ids) {
        const s = host.on(() => sessions.get(sid));
        if (!s) continue;
        s.theme = id;
        host.send("session_lifecycle", "set_session_theme", { session: sid, theme: id });
      }
      applyThemes();
      applyApp();
      render();
    },
  });
}

/** The main color supplied by the theme, else its foreground. */
export function signatureColor(t: TerminalTheme): string {
  return t.main_color ?? t.foreground;
}

/** The theme this terminal was given by hand, or null when it follows the app. */
export function ownTheme(s: SessionInfo): TerminalTheme | null {
  const id = s.theme;
  return id ? S.themes.find((t) => t.id === id) ?? null : null;
}

/** Right-click a project, Project theme: its chrome and every terminal without its own. */
export async function projectThemeMenu(p: Project) {
  const host = dialogHost();
  await loadThemes();
  const app = S.themes.find((t) => t.id === (knownTheme(S.appTheme)));
  pickTheme(t("theme.projectTitle", { name: p.name }), t("theme.projectScope"), S.themes, {
    active: host.on(() => projectTheme(p)),
    reload: async () => { await loadThemes(); return S.themes; },
    none: { label: t("theme.sameAsApp"), theme: app },
    pick: (id) => {
      host.on(() => (id ? projectThemes.set(p.name, id) : projectThemes.delete(p.name)));
      applyThemes();
      applyApp();
      render();
      host.send("project_config", "set_project_theme", { project: p.name, theme: id });
    },
  });
}
