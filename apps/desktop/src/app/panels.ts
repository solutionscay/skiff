/** Settings, the launch menu, and the Add project dialog. */
import { startCanvas } from "../workspace/canvas";
import { PRESETS } from "../workspace/layoutSlots";
import { glyph } from "../workspace/layoutIcon";
import { createAddProject } from "../workspace/addProject";
import { createLaunchMenu } from "../ui/launchMenu";
import { createSettings } from "../appearance/settings";
import { invoke } from "../platform/invoke";
import { hostInvoke } from "./hostCaps";
import { loadProjects, newSession } from "./daemon";
import { host } from "../terminal/terminalHost";
import { coverPanes } from "../terminal/terminalRuntime";
import { repaintShownPanes } from "../terminal/terminal";
import { showError } from "../ui/alerts";
import { render, scheduleRender } from "./render";
import { collapsed, S, selectedWorktree } from "./state";
import { launchChoices } from "./stateQueries";

import { showSchedule } from "../workspace/ledger";
import { appThemeOf, applyApp, loadThemes, themeOverrides, resetHostThemes } from "../appearance/themes";
import { applyBackdrop } from "../appearance/backdrop";
import { glassFor } from "../appearance/glass";
import { refocusTerminal, selectProject } from "../workspace/view";
import { includeAdded } from "../workspace/profile";
import { skipperStart } from "../workspace/menus";

/**
 * Settings. createSettings builds the Hosts page from hosts.ts, and hosts.ts reaches this
 * file through the context menu, so building it at import ran before hosts.ts had loaded.
 * main.ts calls initPanels once, after every module has loaded. Every other use is inside a
 * function that runs later.
 */
export let settings!: ReturnType<typeof createSettings>;

let saveGlass: ReturnType<typeof setTimeout> | undefined;

export function initPanels() {
  settings = createSettings(
    (a) => {
      S.agents = a;
      render();
    },
    () => refocusTerminal(),
    {
      themes: () => S.themes,
      current: () => S.appTheme,
      overrides: themeOverrides,
      reset: resetHostThemes,
      load: loadThemes,
      set: (id) => {
        S.appTheme = id;
        render();
        invoke("set_appearance", { theme: id }).catch(showError);
      },
      glass: () => glassFor(S.glass, appThemeOf(null)),
      setGlass: (percent) => {
        S.glass = percent;
        applyApp();
        applyBackdrop();
        clearTimeout(saveGlass);
        saveGlass = setTimeout(() => invoke("set_glass", { percent }).catch(showError), 300);
      },
    },
    // Edit › Copy and Paste work in its text fields while it shows. The app wears the app theme while it shows.
    () => {
      S.settingsShown = settings.isOpen;
      if (settings.isOpen) coverPanes(true, "settings");
      else {
        // A Settings action can select another session in the same turn.
        queueMicrotask(() => {
          if (!settings.isOpen && coverPanes(false, "settings")) repaintShownPanes();
        });
      }
      scheduleRender();
    },
    showSchedule,
  );
}

export const launchMenu = createLaunchMenu({
  choices: launchChoices,
  skipper: (p) => skipperStart(p),
  start: (p, w, agent) => {
    S.selectedProject = p.name;
    selectedWorktree.set(p.name, w.path);
    collapsed.delete(w.path);
    S.justAdded = null;
    newSession(w.path, agent?.command ?? null, agent?.id ?? "", agent ? "agent" : "shell").catch(showError);
  },
  openSettings: () => void settings.open(),
  splits: () => PRESETS.map((s) => ({ name: s.name, glyph: glyph(s.make(), 18, 13) })),
  split: (p, w, i) => startCanvas(p, w, i),
  onClose: () => refocusTerminal(),
});

export const addProject = createAddProject(
  async (p, fleet) => {
    S.justAdded = p.name;
    // From a fleet's +: the project goes in after the fleet's last project.
    if (fleet) {
      const order = S.projects.map((x) => x.name).filter((n) => n !== p.name);
      const last = S.projects.filter((x) => x.fleet === fleet).pop();
      order.splice(last ? order.indexOf(last.name) + 1 : order.length, 0, p.name);
      await hostInvoke("project_config", "reorder_projects", { order, fleets: [[p.name, fleet]] }).catch(showError);
    }
    await loadProjects();
    const added = S.projects.find((x) => x.name === p.name);
    if (added) includeAdded(added);
    selectProject(p.name);
    host.querySelector<HTMLButtonElement>(".welcome button")?.focus();
  },
  () => refocusTerminal(),
);
