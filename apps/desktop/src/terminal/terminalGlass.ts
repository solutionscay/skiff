/**
 * xterm's WebGL renderer on glass. With a clear ground it needs four things
 * that it does not do itself, all through its private parts (addon-webgl 0.19):
 *
 * - A wipe before each frame. The renderer paints its ground over the last
 *   frame and never clears. The app keeps the drawing buffer (attachWebgl), so
 *   with a clear ground the old text stays: the ghost frames.
 * - Text edges that add up. Its blend squares the edge's opacity, which makes
 *   text on a clear canvas too light.
 * - Dim text that can be read: xterm draws it at half strength on any ground.
 * - No box behind dim or italic text: xterm keeps those marks beside the
 *   cell's ground color, and paints the ground when there is only a mark.
 *
 * An opaque terminal is left as xterm draws it.
 */
import type { Terminal } from "@xterm/xterm";
import { contrast, mix } from "../appearance/colors";
import { GLASS_CONTRAST } from "../appearance/glass";

type Color = { css: string; rgba: number };
interface Atlas {
  _config: { allowTransparency: boolean; colors: { background: Color } };
  _getForegroundColor(...a: unknown[]): Color;
}
interface Rectangles {
  _themeService: { colors: { background: Color } };
  _updateRectangle(vertices: { attributes: Float32Array }, offset: number, fg: number, bg: number, ...rest: number[]): void;
}
/** The parts used here. The DOM renderer has none of them. */
export interface GlassRenderer {
  _gl?: WebGL2RenderingContext;
  _charAtlas?: Atlas;
  _rectangleRenderer?: { value?: Rectangles };
  clearTextureAtlas?(): void;
}

const clear = new WeakSet<WebGL2RenderingContext>();

/** Before a frame. Does nothing on an opaque terminal. */
export function startFrame(renderer: GlassRenderer, term: Terminal) {
  const gl = renderer._gl;
  if (!gl) return;
  if (!term.options.allowTransparency) {
    if (clear.delete(gl)) gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    return;
  }
  if (!clear.has(gl)) {
    clear.add(gl);
    gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
  }
  if (!fixed) fix(renderer);
  gl.clearColor(0, 0, 0, 0);
  gl.clear(gl.COLOR_BUFFER_BIT);
}

let fixed = false;
/** A frame was drawn before the classes could be reached: its letters are drawn again. */
let missed = false;
const hex = (rgba: number) => "#" + (rgba >>> 8).toString(16).padStart(6, "0");

/** Once for the page: every terminal shares the two classes. */
function fix(renderer: GlassRenderer) {
  const atlas = renderer._charAtlas, rectangles = renderer._rectangleRenderer?.value;
  if (!atlas || !rectangles) {
    missed = true;
    return;
  }
  fixed = true;

  const letters = Object.getPrototypeOf(atlas) as Atlas;
  const color = letters._getForegroundColor;
  letters._getForegroundColor = function (this: Atlas, ...a: unknown[]) {
    const c = color.apply(this, a);
    const [, bgMode, , , , , inverse, dim] = a;
    // A cell with a ground of its own is not glass.
    if (!dim || inverse || bgMode || !this._config.allowTransparency) return c;
    const ground = hex(this._config.colors.background.rgba), text = hex(c.rgba);
    let strength = 0.5;
    while (strength < 1 && contrast(mix(ground, text, strength), ground) < GLASS_CONTRAST) strength += 0.05;
    const alpha = Math.round(Math.min(1, strength) * 255);
    return { css: text + alpha.toString(16).padStart(2, "0"), rgba: ((c.rgba & 0xffffff00) | alpha) >>> 0 };
  };

  const grounds = Object.getPrototypeOf(rectangles) as Rectangles;
  const draw = grounds._updateRectangle;
  grounds._updateRectangle = function (this: Rectangles, vertices, offset, fg, bg, ...rest) {
    draw.call(this, vertices, offset, fg, bg, ...rest);
    // The terminal's own ground, not inverted: as clear as the theme has it. The eighth number is the opacity.
    if (!(bg & 0x3000000) && !(fg & 0x4000000)) vertices.attributes[offset + 7] = (this._themeService.colors.background.rgba & 255) / 255;
  };

  if (missed) renderer.clearTextureAtlas?.();
}
