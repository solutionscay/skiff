import { invoke } from "../platform/invoke";
import { contrast, isLight, mix, readable } from "./colors";
import type { TerminalTheme } from "../platform/types";

/** The surfaces text and marks sit on: bg, panel, raised. Stylesheet defaults until a theme applies. */
let surfaces = ["#0f1216", "#13171c", "#1b2129"];
let lightScheme = false;

/**
 * `c` pushed away from the surfaces (toward black on a light theme, white on
 * a dark one) until it reaches `ratio` on every one of them. A color that
 * already passes comes back unchanged.
 */
function legible(c: string, ratio: number, on = surfaces): string {
  if (!/^#[0-9a-f]{6}/i.test(c)) return c;
  return readable(c, on, ratio);
}

/**
 * A mark color (icon, accent bar, project name) made readable on the current
 * app theme: at least 3:1 on its surfaces. Colors picked for dark themes turn
 * darker on a light one.
 */
export const ink = (c: string): string => {
  let v = inked.get(c);
  if (v === undefined) inked.set(c, (v = legible(c, 3)));
  return v;
};

/** `ink` per color, for the surfaces of the moment. Rows ask for the same few colors on every render. */
const inked = new Map<string, string>();

/** Minimum contrast per text tier and per mark, on every surface. */
const TEXT_MIN: Record<string, number> = {
  "--text": 7, "--text-2": 5.5, "--text-3": 4.5, "--text-dim": 3.2,
  "--state-waiting-text": 4.5, "--state-done": 4.5, "--state-idle": 3.2, "--error": 4.5,
  "--state-working": 3, "--state-waiting": 3, "--project-default": 3, "--accent": 3,
};

/** The CSS variables the app theme sets. The stylesheet provides the loading fallback. */
const VARS = [
  "--bg", "--bg-deep", "--bg-panel", "--bg-raised", "--rule", "--rule-strong",
  "--frame", "--head", "--item", "--sel", "--sel-bar",
  "--text", "--text-2", "--text-3", "--text-dim",
  "--state-working", "--state-waiting", "--state-waiting-text", "--state-waiting-bg", "--state-waiting-rule",
  "--state-done", "--state-idle", "--error", "--project-default", "--accent",
  "--flag", "--flag-wash", "--flag-edge", "--band-ink",
  "--hover", "--press",
  "--error-bg", "--error-bg-hover", "--error-rule", "--error-text",
  "--danger", "--danger-hover", "--danger-text", "--ok", "--scrim", "--on-working", "--watch", "--rank",
  "--diff-add", "--diff-del",
];

/** The app background for the next start screen, so the first paint has this run's color. */
function keepStartBg(bg: string | undefined) {
  try {
    if (bg) localStorage.setItem("skiff.startBg", bg);
    else localStorage.removeItem("skiff.startBg");
  } catch {
    /* the next start paints Harbor's */
  }
}

/**
 * App colors from a terminal theme: surfaces step from the background toward
 * the foreground, text steps back, and the states take the theme's blue,
 * yellow, and red. `null` returns to the stylesheet defaults.
 */
export function applyAppTheme(t: TerminalTheme | null) {
  const root = document.documentElement.style;
  if (!t) {
    keepStartBg(undefined);
    for (const v of VARS) root.removeProperty(v);
    root.removeProperty("color-scheme");
    surfaces = ["#0f1216", "#13171c", "#1b2129"];
    lightScheme = false;
    inked.clear();
    void invoke("set_window_dark", { dark: true }).catch(() => {});
    return;
  }
  const set = themeVars(t);
  keepStartBg(set["--bg"]);
  inked.clear();
  for (const [k, v] of Object.entries(set)) root.setProperty(k, v);
  root.setProperty("color-scheme", lightScheme ? "light" : "dark");
  // The GNOME header bar and its menu follow the app theme.
  void invoke("set_window_dark", { dark: !lightScheme }).catch(() => {});
}

/**
 * The app colors a theme gives, without applying them: for a part of the
 * window in another project's theme, as mission control's lanes are.
 * `color-scheme` is in the set too.
 */
export function appThemeVars(t: TerminalTheme): Record<string, string> {
  const keep = [surfaces, lightScheme] as const;
  const set = themeVars(t);
  set["color-scheme"] = lightScheme ? "light" : "dark";
  [surfaces, lightScheme] = keep;
  inked.clear();
  return set;
}

/** The hue of a color, 0 to 360. */
function hueOf(c: string): number {
  const n = parseInt(c.slice(1, 7), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((x) => x / 255);
  const max = Math.max(r, g, b), d = max - Math.min(r, g, b);
  return !d ? 0 : (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) * 60;
}

/**
 * The accent of a built-in theme whose selection has the theme's own hue: its
 * main color. The edge of the pane in use and the selection then agree. A
 * theme whose selection is in its palette's magenta or violet keeps the
 * magenta, and so does a theme file a person made: null.
 */
function ownAccent(t: TerminalTheme): string | null {
  if (t.source !== "built-in" || !t.main_color || !t.selection) return null;
  const gap = Math.abs(hueOf(t.selection) - hueOf(t.palette[5])) % 360;
  return Math.min(gap, 360 - gap) > 40 ? t.main_color : null;
}

/** The theme's app colors. Sets the surfaces the contrast checks use. */
function themeVars(t: TerminalTheme): Record<string, string> {
  const bg = t.background;
  const fg = t.foreground;
  const light = isLight(bg);
  const [, red, , yellow, blue, magenta] = t.palette;
  const set: Record<string, string> = t.ui ? fromUi(t.ui, t) : {
    "--bg": bg,
    "--bg-deep": light ? mix(bg, fg, 0.04) : mix(bg, "#000000", 0.25),
    "--bg-panel": mix(bg, fg, 0.05),
    "--bg-raised": mix(bg, fg, 0.1),
    "--rule": mix(bg, fg, 0.14),
    "--rule-strong": mix(bg, fg, 0.22),
    "--text": fg,
    "--text-2": mix(fg, bg, 0.15),
    "--text-3": mix(fg, bg, 0.35),
    "--text-dim": mix(fg, bg, 0.5),
    "--state-working": blue,
    "--state-waiting": yellow,
    "--state-waiting-text": mix(yellow, fg, 0.3),
    "--state-waiting-bg": mix(bg, yellow, 0.12),
    "--state-waiting-rule": mix(bg, yellow, 0.4),
    "--state-done": mix(fg, bg, 0.35),
    "--state-idle": mix(fg, bg, 0.5),
    "--error": red,
    "--project-default": ownAccent(t) ?? magenta,
  };
  set["--accent"] = set["--project-default"];
  Object.assign(set, roles(set));
  // Enforce contrast last, so theme files and derived mixes both pass.
  surfaces = [set["--bg"], set["--bg-panel"], set["--bg-raised"], set["--head"]];
  lightScheme = isLight(set["--bg"]);
  for (const [k, min] of Object.entries(TEXT_MIN)) set[k] = legible(set[k], min);
  // The selection takes the theme's ink: a calm mark in every theme, never its accent or a project color.
  set["--sel"] = mix(set["--item"], set["--text"], lightScheme ? 0.1 : 0.12);
  set["--sel-bar"] = set["--text"];
  Object.assign(set, alerts(set, t.palette[2]));
  Object.assign(set, flag(set, t.ui?.warning ?? t.palette[3]));
  // The watcher's teal takes the theme's cyan.
  set["--watch"] = legible(t.palette[6], 3);
  // The Skiff agent's rank stripes: the theme's yellow, toward the text, off the waiting amber.
  set["--rank"] = legible(mix(t.palette[3], set["--text"], 0.35), 3);
  // The stylesheet's pale diff colors read only on a dark ground.
  set["--diff-add"] = lightScheme ? legible(t.palette[2], 4.5) : "#7fd08a";
  set["--diff-del"] = lightScheme ? legible(t.palette[1], 4.5) : "#ff8a80";
  set["--hover"] = lightScheme ? "rgba(0, 0, 0, 0.05)" : "rgba(255, 255, 255, 0.05)";
  set["--press"] = lightScheme ? "rgba(0, 0, 0, 0.09)" : "rgba(255, 255, 255, 0.09)";
  return set;
}

/** `c` with its hue kept, lightness 0.5 to 0.6 and saturation 0.9 or more: a color for a fill, not for text. */
function fill(c: string): string {
  if (!/^#[0-9a-f]{6}/i.test(c)) return c;
  const n = parseInt(c.slice(1, 7), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((x) => x / 255);
  const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min, l = (max + min) / 2;
  const sat = d ? d / (1 - Math.abs(2 * l - 1)) : 0;
  const hue = !d ? 0 : (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) * 60;
  const L = Math.min(0.6, Math.max(0.5, l)), S = Math.max(0.9, sat), C = (1 - Math.abs(2 * L - 1)) * S;
  const X = C * (1 - Math.abs(((hue / 60) % 2) - 1)), m = L - C / 2;
  const [R, G, B] = hue < 60 ? [C, X, 0] : hue < 120 ? [X, C, 0] : hue < 180 ? [0, C, X] : hue < 240 ? [0, X, C] : hue < 300 ? [X, 0, C] : [C, 0, X];
  return "#" + [R, G, B].map((x) => Math.round((x + m) * 255).toString(16).padStart(2, "0")).join("");
}

/**
 * "Needs you" as a fill. The waiting color above is pushed to 3:1, as text
 * must be, so a light theme's yellow turns brown. A band needs to stand off
 * its surface, not to be readable: the theme's warning hue at a flag's
 * lightness, washed into the item until the band shows, and the text pushed
 * until it reads on the band.
 */
function flag(v: Record<string, string>, warning: string): Record<string, string> {
  const raw = fill(warning), item = v["--item"];
  let k = lightScheme ? 0.2 : 0.22, wash = mix(item, raw, k);
  while (contrast(wash, item) < 1.13 && k < 0.6) wash = mix(item, raw, (k += 0.04));
  return { "--flag": raw, "--flag-wash": wash, "--flag-edge": mix(item, raw, lightScheme ? 0.75 : 0.6), "--band-ink": readable(v["--text"], [wash], 7) };
}

/** Lightness for sorting: a lighter color stands further from black. */
const lightness = (c: string) => contrast("#000000", c);

/**
 * The value scale, one role per step: the frame is the darkest of the theme's
 * surfaces, the item (a row, page or tab you can press) the lightest, and a
 * section head halfway between. Light and dark themes take the same order.
 */
function roles(v: Record<string, string>): Record<string, string> {
  const [frame, , item] = [v["--bg"], v["--bg-deep"], v["--bg-panel"]].sort((a, b) => lightness(a) - lightness(b));
  return { "--frame": frame, "--item": item, "--head": mix(frame, item, 0.5) };
}

/** Error banners, the destructive button, the ok dot, and the modal scrim, from the theme's red and green. */
function alerts(v: Record<string, string>, green: string): Record<string, string> {
  const bg = v["--bg"];
  const red = v["--error"];
  const errorBg = mix(bg, red, lightScheme ? 0.1 : 0.14);
  const danger = lightScheme ? mix(red, "#000000", 0.15) : mix(bg, red, 0.45);
  const dangerText = lightScheme ? "#ffffff" : mix("#ffffff", red, 0.12);
  const working = v["--state-working"];
  const onWorking = [v["--bg-deep"], "#ffffff", "#000000"].reduce((a, b) => (contrast(b, working) > contrast(a, working) ? b : a));
  return {
    "--error-bg": errorBg,
    "--error-bg-hover": mix(bg, red, lightScheme ? 0.16 : 0.2),
    "--error-rule": mix(bg, red, 0.4),
    "--error-text": legible(mix(red, v["--text"], 0.2), 4.5, [errorBg, ...surfaces]),
    "--danger": danger,
    "--danger-hover": mix(danger, lightScheme ? "#000000" : "#ffffff", 0.1),
    "--danger-text": dangerText,
    "--ok": legible(green, 3),
    "--scrim": lightScheme ? "rgba(0, 0, 0, 0.32)" : "rgba(5, 7, 10, 0.72)",
    "--on-working": onWorking,
  };
}

/**
 * A theme file's own app colors (Superset's ui block, shadcn names). Any
 * missing key falls back to a mix of background and foreground. `primary` is
 * the accent. `working`, Skiff's own key, keeps the working state off it.
 */
function fromUi(u: Record<string, string>, t: TerminalTheme): Record<string, string> {
  const bg = u.background ?? t.background;
  const fg = u.foreground ?? t.foreground;
  const muted = u.mutedForeground ?? mix(fg, bg, 0.45);
  const warning = u.warning ?? t.palette[3];
  const border = u.border ?? mix(bg, fg, 0.14);
  return {
    "--bg": bg,
    "--bg-deep": u.tertiary ?? u.sidebar ?? (isLight(bg) ? mix(bg, fg, 0.04) : mix(bg, "#000000", 0.25)),
    "--bg-panel": u.sidebar ?? u.card ?? mix(bg, fg, 0.05),
    "--bg-raised": u.secondary ?? u.muted ?? mix(bg, fg, 0.1),
    "--rule": border,
    "--rule-strong": mix(border, fg, 0.12),
    "--text": fg,
    "--text-2": u.sidebarForeground ?? mix(fg, bg, 0.15),
    "--text-3": mix(fg, muted, 0.5),
    "--text-dim": muted,
    "--state-working": u.working ?? u.primary ?? t.palette[4],
    "--state-waiting": warning,
    "--state-waiting-text": mix(warning, fg, 0.3),
    "--state-waiting-bg": mix(bg, warning, 0.12),
    "--state-waiting-rule": mix(bg, warning, 0.4),
    "--state-done": mix(fg, muted, 0.5),
    "--state-idle": muted,
    "--error": u.destructive ?? t.palette[1],
    "--project-default": u.primary ?? t.palette[5],
  };
}
