/**
 * A Skipper's face: the generated avatar chosen in its own folder
 * (`avatar.toml` in the Skiff agent's folder, `fleets/<fleet>/` or
 * `projects/<project>/`). Skiff writes a random one there the first time it
 * reads a Skipper's folder, so each face stays. Until then the face is
 * generated from the name, and the Admiral's is the bicorne. The same file keeps the color picked in Avatar… (`color`). With
 * none, the face takes a swatch near the color of the theme its Skipper's
 * pane wears (`avatarColor`), so the body follows a theme change.
 *
 * Those choices are read on this computer's own route whichever Host is
 * selected. A remote Host's Skippers have a face generated from the Host and
 * the scope, until one is picked: this computer keeps that choice
 * (remoteAvatars.ts). A face is the Host's that draws it:
 * the bound route (`withinHost`) gives the Host, its session and its theme.
 * So a Host switch changes no face.
 */
import { allRoutes, invoke, invokeAt, pageRoute } from "../platform/invoke";
import { ADMIRAL_BAND, admiralAvatar, AVATAR_SWATCHES, avatarColor, hash, avatarStyle, DEFAULT_FINISH, FINISH_DEFS_ID, finishDefs, parseFinish, skipperAvatar, type Finish } from "../appearance/skipperAvatar";
import { place } from "../app/stateQueries";
import { S } from "../app/state";
import type { TerminalTheme } from "../platform/types";
import { projectSkipperOf, skiffAgentSession } from "../app/skiffAgent";
import { appThemeOf, signatureColor, themeIdFor } from "../appearance/themes";
import { DEFAULT_THEME } from "../appearance/colors";
import { render } from "../app/renderRequest";
import { closeOnBackdropOrEscape, dialogFrame, dialogHeader } from "../ui/dialogParts";
import { pickColor } from "../appearance/colorPicker";
import { remoteAvatar, setRemoteAvatar, type Choice } from "./remoteAvatars";
import { button, h } from "../ui/dom";
import { t } from "../i18n";

/** This computer's own choices, by scope: "" for the Admiral. */
let chosen = new Map<string, Choice>();

/** The Host of the face being drawn: the bound route's endpoint. `null`: this computer. */
const faceHost = () => pageRoute()?.endpoint ?? null;

/** The face of `scope` on `host`: its choice, else on a remote Host a seed from the Host and the scope. */
function choiceOf(scope: string | null, host = faceHost()): Choice | undefined {
  if (host === null) return chosen.get(scope ?? "");
  if (scope === null) return undefined;
  return remoteAvatar(host, scope) ?? { seed: 1 + (hash(`${host}\0${scope}`) % 9999), color: null };
}

/** Face geometry and static finish images. Bound the cache for Avatar… shuffles. */
const faces = new Map<string, SVGElement>();
const FACE_CACHE_SIZE = 64;
const rasterized = new WeakMap<SVGElement, Promise<string>>();

/** Decode each static finish once. Keep the SVG if canvas is unavailable. */
function rasterLayer(uri: string, pixels: number): Promise<string> {
  return new Promise((resolve) => {
    const image = new Image();
    image.onerror = () => resolve(uri);
    image.onload = () => {
      try {
        const canvas = document.createElement("canvas");
        canvas.width = canvas.height = pixels;
        const context = canvas.getContext("2d");
        if (!context) return resolve(uri);
        context.drawImage(image, 0, 0, pixels, pixels);
        resolve(canvas.toDataURL("image/png"));
      } catch {
        resolve(uri);
      }
    };
    image.src = uri;
  });
}

/**
 * A face's drawing. A `sample` (a random face in Settings › Appearance or in
 * Avatar…) is drawn once: its finish stays an SVG image, with no PNG and no
 * cache entry. A PNG costs about 27 ms of canvas drawing and encoding on the
 * page's thread for each face, and a strip of new samples on each Settings
 * open blocked the page's paint and scroll for about half a second.
 */
function faceDrawing(scope: string | null, seed: number, color: string, sample = false): SVGElement {
  // Four pixels per SVG unit at device scale keep the row size ladder sharp,
  // including CSS zoom. The image has a 16-unit margin for fur and shadows.
  const pixels = Math.ceil(256 * (window.devicePixelRatio || 1));
  const key = JSON.stringify([scope, seed, finish, color, pixels]);
  let template = sample ? undefined : faces.get(key);
  if (!template) {
    const holder = document.createElement("span");
    holder.innerHTML = scope === null ? admiralAvatar(finish) : skipperAvatar(scope, seed, finish);
    template = holder.firstElementChild as SVGElement;
    // SVG filters inside an animated SVG repaint even while a transform holds.
    // Image documents keep the same finish, but the browser caches their pixels.
    // Leave the moving groups and crisp visor/eyes in the outer SVG.
    if (finish !== "flat") {
      const defs = document.getElementById(FINISH_DEFS_ID)!.firstElementChild!;
      for (const layer of template.querySelectorAll<SVGElement>("[filter]")) {
        if (!template.contains(layer)) continue; // An outer filtered layer already includes it.
        const image = document.createElementNS("http://www.w3.org/2000/svg", "image");
        const source = document.createElementNS("http://www.w3.org/2000/svg", "svg");
        source.setAttribute("viewBox", "-16 -16 64 64");
        source.setAttribute("width", String(pixels));
        source.setAttribute("height", String(pixels));
        source.style.setProperty("--pc", color);
        source.append(defs.cloneNode(true), layer.cloneNode(true));
        image.setAttribute("x", "-16");
        image.setAttribute("y", "-16");
        image.setAttribute("width", "64");
        image.setAttribute("height", "64");
        const uri = "data:image/svg+xml," + encodeURIComponent(new XMLSerializer().serializeToString(source));
        image.setAttribute("href", uri);
        if (!sample) {
          const ready = rasterLayer(uri, pixels);
          rasterized.set(image, ready);
          void ready.then((png) => image.setAttribute("href", png));
        }
        layer.replaceWith(image);
      }
    }
    if (sample) {
      template.setAttribute("style", avatarStyle(scope ?? "Admiral", scope === null ? 0 : seed));
      return template;
    }
    if (faces.size >= FACE_CACHE_SIZE) faces.delete(faces.keys().next().value!);
    faces.set(key, template);
  }
  const svg = template.cloneNode(true) as SVGElement;
  const layers = template.querySelectorAll<SVGElement>("image");
  svg.querySelectorAll<SVGElement>("image").forEach((image, i) => {
    const ready = rasterized.get(layers[i]);
    if (ready) void ready.then((png) => {
      if (image.getAttribute("href") !== png) image.setAttribute("href", png);
    });
  });
  // Geometry stays, but the blink and turn start at their current phase.
  svg.setAttribute("style", avatarStyle(scope ?? "Admiral", scope === null ? 0 : seed));
  return svg;
}

/** Scopes already read, so a face with no choice asks once. */
const asked = new Set<string>();
let reading = false;

/** Every Skipper with a folder on this computer: "" for the Admiral, then fleets and projects. None for a remote Host. */
export const avatarScopes = () => (faceHost() === null ? [...chosen.keys()] : []);

type Avatar = { scope: string; seed: number; color?: string | null };

/**
 * Reads this computer's choices again on its own route, then draws. Called
 * with every projects read. A failed read keeps the choices it has.
 */
export async function loadSkipperAvatars() {
  const local = allRoutes().find((r) => r.endpoint === null);
  const read = local ? invokeAt<Avatar[]>(local, "skipper_avatars") : pageRoute() ? null : invoke<Avatar[]>("skipper_avatars");
  const list = await read?.catch(() => null);
  if (!list) return;
  const next = new Map(list.map((a): [string, Choice] => [a.scope, { seed: a.seed, color: a.color ?? null }]));
  if (JSON.stringify([...next]) === JSON.stringify([...chosen])) return;
  chosen = next;
  render("skipper-avatars");
}

const projectOf = (scope: string) => S.projects.find((p) => p.name === scope) ?? null;

/**
 * The face's color: the color picked in Avatar…, else a swatch near the
 * theme's (`avatarColor`). The theme's color is the signature color (its main color, else its
 * foreground) of the theme the Skipper's pane wears, as a themed session's
 * agent icon shows it. Not the theme's --accent: a theme with no `ui`
 * block gives its magenta there, the same purple for nearly every theme. Its
 * session theme, else its project's, else the app's, as `themeIdFor` gives
 * the pane. With no session, or a session in no project, the scope's
 * project theme, else the app theme. The Admiral follows its own the same way.
 * Each face resolves its own Skipper and sets --pc on itself, so it never
 * takes the focused pane's theme or a color an ancestor sets.
 */
const faceColor = (scope: string | null) => colorOf(scope, choiceOf(scope), themeColor(scope));

// The Admiral's band is his own teal in every theme, unless a color is picked for him in Avatar….
// A project's Skipper wears its project's color: one color names the project, its Skipper and its panes.
// A color picked in Avatar… still wins. A fleet has no color: its Skipper takes a swatch, as before.
const colorOf = (scope: string | null, choice: Choice | undefined, theme: string) =>
  scope === null ? (choice?.color ? avatarColor("Admiral", choice.color, theme) : ADMIRAL_BAND) : avatarColor(scope, choice?.color ?? projectOf(scope)?.color ?? null, theme);

function themeColor(scope: string | null): string {
  const s = scope === null ? skiffAgentSession() : projectSkipperOf(scope);
  const t = s && (s.theme || place(s)) ? S.themes.find((x) => x.id === themeIdFor(s)) : appThemeOf(scope === null ? null : projectOf(scope));
  return signatureOf(t);
}

function signatureOf(theme: TerminalTheme | null | undefined): string {
  const own = theme ?? S.themes.find((x) => x.id === DEFAULT_THEME);
  // A literal, never var(--accent): an ancestor (a Mission control lane, the app in a pane's theme) may set that.
  return own ? signatureColor(own) : STYLESHEET_ACCENT;
}

/** The stylesheet's accent, before any theme loads. */
const STYLESHEET_ACCENT = "#b69cff";

/**
 * The faces' finish: plush (the default), gummy or flat (Settings ›
 * Appearance › Avatar finish). A look of this app, as the font size is: kept
 * in localStorage, not in projects.toml, so it changes nothing a daemon or a
 * Host reads. A pick is kept as it is, the default too.
 */
const FINISH_KEY = "skiff.avatarFinish";
let finish: Finish = (() => {
  try {
    return parseFinish(localStorage.getItem(FINISH_KEY));
  } catch {
    return DEFAULT_FINISH;
  }
})();

export const avatarFinish = () => finish;

/** Sets the finish and draws every face again. */
export function setAvatarFinish(f: Finish) {
  if (f === finish) return;
  finish = f;
  try {
    localStorage.setItem(FINISH_KEY, f);
  } catch {
    /* the finish lasts for this run */
  }
  render("skipper-avatars");
}

/** The finishes' filters, once per document, before the first face that uses them. */
function ensureDefs() {
  if (finish === "flat" || document.getElementById(FINISH_DEFS_ID)) return;
  document.body.insertAdjacentHTML("beforeend", finishDefs());
}

/** What a face shows, for the row signatures. */
export const faceSig = (scope: string | null) => [choiceOf(scope)?.seed ?? null, faceColor(scope), finish];

/**
 * `scope`: a project's name, `fleet:<name>`, or null for the Admiral. `px` at zoom 1.
 * `seed`: a face to show in place of the chosen one. `paint`: a color in place of its own.
 */
export function skipperFace(scope: string | null, px: number, seed?: number, paint?: string): HTMLElement {
  const face = h("span", "skipper-face");
  face.style.setProperty("--face", String(px));
  const color = paint ?? faceColor(scope);
  face.style.setProperty("--pc", color);
  const key = scope ?? "";
  const n = seed ?? choiceOf(scope)?.seed;
  // A new Skipper's folder on this computer gets its random face on the next read.
  if (seed === undefined && n === undefined && faceHost() === null && !asked.has(key)) {
    asked.add(key);
    if (!reading) {
      reading = true;
      queueMicrotask(() => void loadSkipperAvatars().finally(() => (reading = false)));
    }
  }
  ensureDefs();
  face.appendChild(faceDrawing(scope, n ?? 0, color, seed !== undefined));
  return face;
}

/**
 * The face of a Skipper whose Host has not answered yet, so no Host is bound
 * for it. Its shape is the Host's own. Its color is the picked one, else the
 * app theme's, because its session and its project are not known.
 */
export function awayFace(host: string | null, scope: string | null, px: number): HTMLElement {
  const [seed, color] = awaySig(host, scope);
  return skipperFace(scope, px, seed ?? 0, color);
}

/** What an `awayFace` shows, for the row signatures. */
export function awaySig(host: string | null, scope: string | null): [seed: number | null, color: string, finish: Finish] {
  const choice = choiceOf(scope, host);
  return [choice?.seed ?? null, colorOf(scope, choice, signatureOf(appThemeOf(null))), finish];
}

/**
 * Avatar…: twelve generated faces, then the twelve color swatches. A click on
 * a face picks it and closes; Shuffle draws twelve more. A click on a swatch
 * sets the color and stays open, so the faces show it; Custom color… opens
 * the color picker, and Reset color goes back to the theme's swatch. Esc or a
 * click outside closes. The keys go back to what held them.
 *
 * The dialog is the bound Host's, also if another one comes on screen while it
 * is open: it keeps that Host and its theme's color from the start.
 */
export function setAvatarDialog(scope: string | null, name: string, done: () => void) {
  const title = t("skipper.avatarTitle", { name });
  const back = document.activeElement as HTMLElement | null;
  const { overlay, panel } = dialogFrame("confirm-panel av-panel", "dialog", title);
  const close = () => {
    overlay.remove();
    back?.focus?.();
  };
  const host = faceHost();
  const theme = themeColor(scope);
  const choice = () => choiceOf(scope, host);
  const color = () => colorOf(scope, choice(), theme);
  /** A remote Host's choice stays on this computer. This computer's own goes to the Skipper's folder, on its own route. */
  const save = async (next: Partial<Choice>) => {
    if (host !== null) return setRemoteAvatar(host, scope ?? "", { ...choice()!, ...next });
    const [cmd, args] = next.seed === undefined
      ? ["set_skipper_avatar_color", { scope: scope ?? "", color: next.color }] as const
      : ["set_skipper_avatar", { scope: scope ?? "", seed: next.seed }] as const;
    const local = allRoutes().find((r) => r.endpoint === null);
    await (local ? invokeAt(local, cmd, args) : invoke(cmd, args));
    await loadSkipperAvatars();
  };
  const now = choice()?.seed ?? 1;
  let base = Math.floor((now - 1) / 12) * 12;
  const grid = h("div", "av-grid");
  const error = h("div", "prompt-error");
  error.setAttribute("role", "alert");
  const draw = () => {
    grid.replaceChildren(
      ...Array.from({ length: 12 }, (_, i) => {
        const seed = base + i + 1;
        const b = button("av-opt", "", async () => {
          try {
            await save({ seed });
            close();
            done();
          } catch (e) {
            error.textContent = String(e);
          }
        });
        b.setAttribute("aria-label", t("avatar.seed", { seed }));
        b.setAttribute("aria-pressed", String(seed === now));
        b.appendChild(skipperFace(scope, 32, seed, color()));
        return b;
      }),
    );
  };
  const shuffle = button("av-act", t("avatar.shuffle"), () => {
    base += 12;
    draw();
    grid.querySelector<HTMLButtonElement>(".av-opt")?.focus();
  });
  const swatches = h("div", "av-swatches");
  const custom = button("av-act", t("avatar.customColor"), () =>
    pickColor({ title: t("avatar.colorTitle", { name }), start: color(), action: t("color.action"), submit: (hex) => setColor(hex) }));
  const reset = button("av-act", t("avatar.resetColor"), () => void setColor(null).then(() => swatches.querySelector<HTMLButtonElement>(".av-swatch")?.focus()).catch((e) => (error.textContent = String(e))));
  const setColor = async (color: string | null) => {
    await save({ color });
    paintColors();
    draw();
    done();
  };
  const paintColors = () => {
    const own = choice()?.color ?? null;
    reset.disabled = !own;
    swatches.replaceChildren(
      ...AVATAR_SWATCHES.map((c) => {
        const b = button("av-swatch", "", () => void setColor(c).then(() => swatches.querySelector<HTMLButtonElement>(`[data-color="${c}"]`)?.focus()).catch((e) => (error.textContent = String(e))));
        b.dataset.color = c;
        b.style.setProperty("--sw", c);
        b.setAttribute("aria-label", t("avatar.color", { color: c }));
        b.setAttribute("aria-pressed", String(own === c));
        return b;
      }),
    );
  };
  paintColors();
  const acts = h("div", "av-acts");
  acts.append(shuffle, custom, reset);
  panel.append(dialogHeader(title, close), grid, swatches, acts, error);
  overlay.appendChild(panel);
  closeOnBackdropOrEscape(overlay, close);
  document.body.appendChild(overlay);
  draw();
  (grid.querySelector<HTMLButtonElement>('[aria-pressed="true"]') ?? grid.querySelector<HTMLButtonElement>(".av-opt"))?.focus();
}
