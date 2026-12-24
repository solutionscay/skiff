/**
 * The ground behind the glass where the system gives no blur: one still
 * picture under the whole app. It is the shown project's background, blurred
 * and calmed, or a soft light and dark in the theme's own hue. Drawn once per
 * picture and theme: the level of the glass changes only the surfaces over it.
 */
import { glassOn, glassTheme, GROUND } from "./glass";
import { isLight, rgb } from "./colors";
import { isMac } from "../app/keys";

/** The blurred picture, in points. Small: the smooth curve between them is the blur. */
const NX = 32, NY = 20;
/** What is drawn. The page stretches it over the window. */
const W = 560, H = 350;

let canvas: HTMLCanvasElement | null = null;
let drawn = "";

/** Call on every render. Draws only when the picture or the theme changed. `url`: the project's picture. */
export function applyGround(url: string | null) {
  if (!glassOn() || isMac) {
    canvas?.remove();
    canvas = null;
    drawn = "";
    return;
  }
  const t = glassTheme();
  const main = t?.main_color ?? t?.foreground ?? "#8aa0b8";
  const light = !!t && isLight(t.ui?.background ?? t.background);
  const key = `${url ?? ""} ${main} ${light}`;
  if (key === drawn) return;
  drawn = key;
  if (!canvas) {
    canvas = document.createElement("canvas");
    canvas.id = "glass-ground";
    canvas.width = W;
    canvas.height = H;
    canvas.setAttribute("aria-hidden", "true");
    document.body.prepend(canvas);
    paint(softLight(), main, light);
  }
  if (!url) return paint(softLight(), main, light);
  void picture(url).then((field) => {
    if (key === drawn) paint(field, main, light);
  }, () => {
    if (key === drawn) paint(softLight(), main, light);
  });
}

/** One number for the light of each point, 0 to 1, and how far its color is from gray. */
type Field = { v: Float32Array; tint: Float32Array };

/** Light from the top left, a weaker one at the foot right, dark between them. */
function softLight(): Field {
  const v = new Float32Array(NX * NY);
  const spot = (x: number, y: number, cx: number, cy: number, rx: number, ry: number) => Math.exp(-(((x - cx) / rx) ** 2) - ((y - cy) / ry) ** 2);
  for (let j = 0; j < NY; j++) {
    for (let i = 0; i < NX; i++) {
      const x = i / (NX - 1), y = j / (NY - 1);
      v[j * NX + i] = Math.min(1, 0.1 + 0.85 * spot(x, y, 0.28, 0.02, 0.42, 0.62) + 0.7 * spot(x, y, 0.86, 1.02, 0.4, 0.58) + 0.22 * spot(x, y, 0.62, 0.42, 0.3, 0.35));
    }
  }
  return { v, tint: new Float32Array(NX * NY * 3) };
}

async function picture(url: string): Promise<Field> {
  const img = new Image();
  img.src = url;
  await img.decode();
  const small = document.createElement("canvas");
  small.width = NX * 4;
  small.height = NY * 4;
  const g = small.getContext("2d", { willReadFrequently: true })!;
  const scale = Math.max(small.width / img.naturalWidth, small.height / img.naturalHeight);
  const w = img.naturalWidth * scale, h = img.naturalHeight * scale;
  g.imageSmoothingQuality = "high";
  g.drawImage(img, (small.width - w) / 2, (small.height - h) / 2, w, h);
  const px = g.getImageData(0, 0, small.width, small.height).data;
  const v = new Float32Array(NX * NY), tint = new Float32Array(NX * NY * 3);
  for (let j = 0; j < NY; j++) {
    for (let i = 0; i < NX; i++) {
      const sum = [0, 0, 0];
      for (let y = 0; y < 4; y++) for (let x = 0; x < 4; x++) for (let c = 0; c < 3; c++) sum[c] += px[((j * 4 + y) * small.width + i * 4 + x) * 4 + c] / (16 * 255);
      const l = 0.2126 * sum[0] + 0.7152 * sum[1] + 0.0722 * sum[2], at = j * NX + i;
      v[at] = l;
      for (let c = 0; c < 3; c++) tint[at * 3 + c] = sum[c] - l;
    }
  }
  // Twice: no edge of the picture is left.
  for (let k = 0; k < 2; k++) {
    blur(v, 1);
    blur(tint, 3);
  }
  // The picture's own light and dark fill the range, however flat or bright it is.
  const lo = Math.min(...v), hi = Math.max(...v), range = Math.max(hi - lo, 0.15);
  for (let k = 0; k < v.length; k++) v[k] = 0.05 + (0.85 * (v[k] - lo)) / range;
  return { v, tint };
}

/** Each point takes the mean of its neighbors, a sixth of the picture wide. */
function blur(a: Float32Array, n: number) {
  const mean = (count: number, step: number, from: number, r: number) => {
    const line = Array.from({ length: count }, (_, k) => a[from + k * step]);
    for (let k = 0; k < count; k++) {
      let sum = 0;
      for (let q = k - r; q <= k + r; q++) sum += line[Math.min(count - 1, Math.max(0, q))];
      a[from + k * step] = sum / (2 * r + 1);
    }
  };
  for (let c = 0; c < n; c++) {
    for (let j = 0; j < NY; j++) mean(NX, n, j * NX * n + c, 3);
    for (let i = 0; i < NX; i++) mean(NY, NX * n, i * n + c, 2);
  }
}

/** The weights of a smooth curve at `f` between the points 1 and 2 of 4. */
const curve = (f: number) => [((1 - f) ** 3) / 6, (3 * f ** 3 - 6 * f * f + 4) / 6, (-3 * f ** 3 + 3 * f * f + 3 * f + 1) / 6, f ** 3 / 6];

/** `n` channels of points drawn as one smooth surface. */
function spread(src: Float32Array, n: number): Float32Array {
  const line = new Float32Array(W * NY * n), out = new Float32Array(W * H * n);
  const at = (k: number, max: number) => Math.min(max - 1, Math.max(0, k));
  for (let x = 0; x < W; x++) {
    const p = (x / (W - 1)) * (NX - 1), i = Math.floor(p), k = curve(p - i);
    for (let j = 0; j < NY; j++) for (let c = 0; c < n; c++) for (let q = 0; q < 4; q++) line[(j * W + x) * n + c] += k[q] * src[(j * NX + at(i + q - 1, NX)) * n + c];
  }
  for (let y = 0; y < H; y++) {
    const p = (y / (H - 1)) * (NY - 1), j = Math.floor(p), k = curve(p - j);
    for (let q = 0; q < 4; q++) {
      const from = at(j + q - 1, NY) * W * n, to = y * W * n;
      for (let x = 0; x < W * n; x++) out[to + x] += k[q] * line[from + x];
    }
  }
  return out;
}

/** The theme's hue, half gray, so the ground stays quiet. The brightest channel is 1. */
function hue(main: string): number[] {
  const c = rgb(main).map((x) => x / 255);
  const l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
  const calm = c.map((x) => x * 0.5 + l * 0.5), top = Math.max(...calm, 0.01);
  return calm.map((x) => x / top);
}

function paint(field: Field, main: string, light: boolean) {
  const g = canvas?.getContext("2d");
  if (!g) return;
  const [lo, hi] = light ? GROUND.light : GROUND.dark;
  const h = hue(main);
  const v = spread(field.v, 1), tint = spread(field.tint, 3);
  const img = g.createImageData(W, H), px = img.data;
  for (let k = 0; k < W * H; k++) {
    // A grain of less than one step: a dark soft ground shows bands without it.
    const grain = Math.random() - 0.5;
    for (let c = 0; c < 3; c++) {
      const step = lo + (hi - lo) * v[k];
      // On a dark ground the hue takes light away; on a light one it stains the white a little.
      const base = light ? step - (1 - h[c]) * 46 : step * h[c];
      const own = tint[k * 3 + c] * (hi - lo) * 0.3;
      px[k * 4 + c] = Math.round(Math.min(hi, Math.max(lo * (light ? 1 : 0.4), base + own)) + grain);
    }
    px[k * 4 + 3] = 255;
  }
  g.putImageData(img, 0, 0);
}
