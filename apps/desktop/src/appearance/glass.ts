/**
 * Glass: how much of the ground behind the app shows through it, from 0 (off)
 * to 100 (the clearest). The person's setting wins, then the value of the
 * theme on screen, then off. Terminals are the clearest surface. The top bar,
 * the lists, the panels and the foot are more solid. Dialogs and menus are solid.
 *
 * On macOS the ground is the desktop, blurred by the system (src-tauri/src/glass.rs).
 * Elsewhere the window stays solid, and the ground is a picture that Skiff
 * draws (glassGround.ts). Colors only here: no surface is blurred on a frame.
 */
import { isMac } from "../app/keys";
import type { TerminalTheme } from "../platform/types";
import { isLight, mix, readable, rgb } from "./colors";

/** How much of the ground a terminal and a panel show at 100. At 60 they are 76% and 84% solid. */
const PANE_CLEAR = 0.4;
const PANEL_CLEAR = 0.267;
/** A terminal with a light ground in a dark app, or the other way: nearly solid, else its ground turns gray. */
const ODD_CLEAR = 0.08;

/**
 * The darkest and the lightest color the ground has. glassGround.ts keeps its
 * picture in them, and the text is made readable on both. The system's blur on macOS is taken as the same.
 */
export const GROUND = { dark: [0x0c, 0x62], light: [0x9e, 0xff] } as const;
const gray = (v: number) => "#" + v.toString(16).padStart(2, "0").repeat(3);

let level = 0;
let light = false;
let theme: TerminalTheme | null = null;

/** The level a theme gives with this setting, 0 to 100. */
export const glassFor = (set: number | null, t: TerminalTheme | null) => Math.min(100, Math.max(0, set ?? t?.glass ?? 0));
export const glassOn = () => level > 0;
/** The app theme the glass is tinted with. */
export const glassTheme = () => theme;

/** Sets the level for the app theme on screen. True: it changed, and the terminals take it next. */
export function setGlass(next: number, t: TerminalTheme | null): boolean {
  const changed = next !== level;
  const was = light;
  level = next;
  theme = t;
  light = !!t && isLight(t.ui?.background ?? t.background);
  const root = document.documentElement;
  root.classList.toggle("glass", level > 0);
  root.classList.toggle("desktop-glass", level > 0 && isMac);
  const set = (name: string, solid: number) => (level ? root.style.setProperty(name, `${(solid * 100).toFixed(1)}%`) : root.style.removeProperty(name));
  set("--glass-pane", 1 - (PANE_CLEAR * level) / 100);
  set("--glass-panel", 1 - (PANEL_CLEAR * level) / 100);
  return changed || (level > 0 && was !== light);
}

/** `c` over the ground at its worst for the text: the lightest ground of a dark app, the darkest of a light one. */
const over = (c: string, clear: number) => mix(c, gray(light ? GROUND.light[0] : GROUND.dark[1]), clear);

/** The surfaces that text stands on while the glass is on: a panel, a row under the pointer on it, and a terminal's head. */
export function glassSurfaces(panel: string, pane: string): string[] {
  const p = over(panel, (PANEL_CLEAR * level) / 100);
  return [p, mix(p, light ? "#000000" : "#ffffff", 0.12), over(pane, (PANE_CLEAR * level) / 100)];
}

/**
 * A terminal's ground on the glass. `fill`: what the pane paints. `ground`:
 * the color its text is measured on, the same fill over the worst ground.
 */
export function paneGlass(t: TerminalTheme): { fill: string; ground: string } {
  const odd = isLight(t.background) !== light;
  const clear = ((odd ? ODD_CLEAR : PANE_CLEAR) * level) / 100;
  const worst = odd ? gray(light ? GROUND.light[1] : GROUND.dark[0]) : gray(light ? GROUND.light[0] : GROUND.dark[1]);
  return { fill: `rgba(${rgb(t.background).join(", ")}, ${(1 - clear).toFixed(3)})`, ground: mix(t.background, worst, clear) };
}

/** Body text on a terminal's glass: a contrast of 7 at least. The program's gray: 4.5. */
export const glassText = (c: string, ground: string) => readable(c, [ground], 7);
export const glassGray = (c: string, ground: string) => readable(c, [ground], 4.5);
/** The least contrast xterm gives any other color on the glass. */
export const GLASS_CONTRAST = 4.5;
