//! The ground behind the glass, as `appearance/glassGround.ts` draws it: one
//! still picture under the whole app. It is the shown project's background,
//! blurred and calmed, or a soft light and dark in the theme's own hue. Drawn
//! once per picture and theme: the level of the glass changes only the
//! surfaces over it.
use std::{path::Path, sync::Arc};

use gpui::RenderImage;
use image::{Frame, RgbaImage, imageops::FilterType};

use super::{DARK, LIGHT};

/// The blurred picture, in points. Small: the smooth curve between them is the blur.
const NX: usize = 32;
const NY: usize = 20;
/// What is drawn. The window stretches it over itself.
const W: usize = 560;
const H: usize = 350;

/// One number for the light of each point, 0 to 1, and how far its color is from gray.
pub struct Field {
    v: Vec<f32>,
    tint: Vec<f32>,
}

/// Light from the top left, a weaker one at the foot right, dark between them.
pub fn soft_light() -> Field {
    let spot = |x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32| {
        (-((x - cx) / rx).powi(2) - ((y - cy) / ry).powi(2)).exp()
    };
    let mut v = vec![0.; NX * NY];
    for j in 0..NY {
        for i in 0..NX {
            let (x, y) = (i as f32 / (NX - 1) as f32, j as f32 / (NY - 1) as f32);
            v[j * NX + i] = (0.1
                + 0.85 * spot(x, y, 0.28, 0.02, 0.42, 0.62)
                + 0.7 * spot(x, y, 0.86, 1.02, 0.4, 0.58)
                + 0.22 * spot(x, y, 0.62, 0.42, 0.3, 0.35))
            .min(1.);
        }
    }
    Field {
        v,
        tint: vec![0.; NX * NY * 3],
    }
}

/// A picture file as a field: it covers the points, four pixels to a point.
/// `None`: the file is no picture.
pub fn picture(file: &Path) -> Option<Field> {
    let small = image::open(file)
        .ok()?
        .resize_to_fill(NX as u32 * 4, NY as u32 * 4, FilterType::Triangle)
        .into_rgb8();
    let mut v = vec![0.; NX * NY];
    let mut tint = vec![0.; NX * NY * 3];
    for j in 0..NY {
        for i in 0..NX {
            let mut sum = [0f32; 3];
            for y in 0..4 {
                for x in 0..4 {
                    let px = small.get_pixel((i * 4 + x) as u32, (j * 4 + y) as u32);
                    for c in 0..3 {
                        sum[c] += f32::from(px[c]) / (16. * 255.);
                    }
                }
            }
            let l = 0.2126 * sum[0] + 0.7152 * sum[1] + 0.0722 * sum[2];
            let at = j * NX + i;
            v[at] = l;
            for c in 0..3 {
                tint[at * 3 + c] = sum[c] - l;
            }
        }
    }
    // Twice: no edge of the picture is left.
    for _ in 0..2 {
        blur(&mut v, 1);
        blur(&mut tint, 3);
    }
    // The picture's own light and dark fill the range, however flat or bright it is.
    let lo = v.iter().cloned().fold(f32::INFINITY, f32::min);
    let hi = v.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let range = (hi - lo).max(0.15);
    for x in &mut v {
        *x = 0.05 + 0.85 * (*x - lo) / range;
    }
    Some(Field { v, tint })
}

/// Each point takes the mean of its neighbors, a sixth of the picture wide.
fn blur(a: &mut [f32], n: usize) {
    let mut mean = |count: usize, step: usize, from: usize, r: isize| {
        let line: Vec<f32> = (0..count).map(|k| a[from + k * step]).collect();
        for k in 0..count as isize {
            let sum: f32 = (k - r..=k + r)
                .map(|q| line[q.clamp(0, count as isize - 1) as usize])
                .sum();
            a[from + k as usize * step] = sum / (2 * r + 1) as f32;
        }
    };
    for c in 0..n {
        for j in 0..NY {
            mean(NX, n, j * NX * n + c, 3);
        }
        for i in 0..NX {
            mean(NY, NX * n, i * n + c, 2);
        }
    }
}

/// The weights of a smooth curve at `f` between the points 1 and 2 of 4.
fn curve(f: f32) -> [f32; 4] {
    [
        (1. - f).powi(3) / 6.,
        (3. * f.powi(3) - 6. * f * f + 4.) / 6.,
        (-3. * f.powi(3) + 3. * f * f + 3. * f + 1.) / 6.,
        f.powi(3) / 6.,
    ]
}

/// `n` channels of points drawn as one smooth surface.
fn spread(src: &[f32], n: usize) -> Vec<f32> {
    let mut line = vec![0f32; W * NY * n];
    let mut out = vec![0f32; W * H * n];
    let at = |k: isize, max: usize| k.clamp(0, max as isize - 1) as usize;
    for x in 0..W {
        let p = x as f32 / (W - 1) as f32 * (NX - 1) as f32;
        let i = p.floor();
        let k = curve(p - i);
        for j in 0..NY {
            for c in 0..n {
                for (q, weight) in k.iter().enumerate() {
                    line[(j * W + x) * n + c] +=
                        weight * src[(j * NX + at(i as isize + q as isize - 1, NX)) * n + c];
                }
            }
        }
    }
    for y in 0..H {
        let p = y as f32 / (H - 1) as f32 * (NY - 1) as f32;
        let j = p.floor();
        let k = curve(p - j);
        for (q, weight) in k.iter().enumerate() {
            let from = at(j as isize + q as isize - 1, NY) * W * n;
            let to = y * W * n;
            for x in 0..W * n {
                out[to + x] += weight * line[from + x];
            }
        }
    }
    out
}

/// The theme's hue, half gray, so the ground stays quiet. The brightest channel is 1.
fn hue(main: u32) -> [f32; 3] {
    let c = [main >> 16 & 255, main >> 8 & 255, main & 255].map(|x| x as f32 / 255.);
    let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let calm = c.map(|x| x * 0.5 + l * 0.5);
    let top = calm.iter().cloned().fold(0.01, f32::max);
    calm.map(|x| x / top)
}

/// The field as the picture the window shows, in the hue of `main`.
pub fn paint(field: &Field, main: u32, light: bool) -> Arc<RenderImage> {
    let (lo, hi) = if light { LIGHT } else { DARK };
    let (lo, hi) = (lo as f32, hi as f32);
    let h = hue(main);
    let v = spread(&field.v, 1);
    let tint = spread(&field.tint, 3);
    let mut px = vec![255u8; W * H * 4];
    let mut seed = 0x2545_f491u32;
    for k in 0..W * H {
        // A grain of less than one step: a dark soft ground shows bands without it.
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let grain = (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
        for c in 0..3 {
            let step = lo + (hi - lo) * v[k];
            // On a dark ground the hue takes light away; on a light one it stains the white a little.
            let base = if light {
                step - (1. - h[c]) * 46.
            } else {
                step * h[c]
            };
            let own = tint[k * 3 + c] * (hi - lo) * 0.3;
            let floor = lo * if light { 1. } else { 0.4 };
            // A render image holds blue first.
            px[k * 4 + 2 - c] = ((base + own).clamp(floor, hi) + grain).round() as u8;
        }
    }
    let buffer = RgbaImage::from_raw(W as u32, H as u32, px).expect("the buffer has the size");
    Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
}
