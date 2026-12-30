//! The filtered artwork is baked once by face::bake. Each sprite has a
//! 256-entry palette and a PNG of its indices. Only a body or band
//! depends on the chosen color. Turns move the layers, blinks change the
//! visor, and large Crew faces use a second density.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{App, Bounds, Corners, Pixels, RenderImage, Window, point, size};
use image::{Frame, RgbaImage};

use super::{BODIES, Features, Finish, Stance, VIEW_SIDE, fill_of};

const HEAD: usize = 8;
const CAP: usize = 9;
const BUTTON_AND_VISOR: usize = 10;
const VISORS: usize = 12;
const PALETTE: usize = 256 * 7;
pub(super) const SHEET: usize = VISORS + 36;
const ART: &[u8] = include_bytes!("atlas.bin");

// Each sprite can be decoded independently on a cache miss.
fn offset(index: usize) -> usize {
    let start = index * 4;
    u32::from_le_bytes(ART[start..start + 4].try_into().unwrap()) as usize
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Layer {
    sprite: usize,
    tilt: i8,
    fill: Option<[u8; 3]>,
}

// The body's gradient and the filters act on each channel independently.
// Interpolate between samples of the same filter at six input intensities.
fn shade(samples: &[u8], value: u8) -> u8 {
    let (i, start, span) = match value {
        0..=59 => (0, 0, 60),
        60..=119 => (1, 60, 60),
        120..=179 => (2, 120, 60),
        180..=199 => (3, 180, 20),
        _ => (4, 200, 17),
    };
    let t = u16::from(value - start);
    ((u16::from(samples[i]) * (span - t) + u16::from(samples[i + 1]) * t + span / 2) / span) as u8
}

fn mix(a: [u8; 4], b: [u8; 4], t: u16) -> [u8; 4] {
    if a == b {
        return a;
    }
    let mut result = [0; 4];
    for i in 0..4 {
        result[i] = ((a[i] as u16 * (256 - t) + b[i] as u16 * t) >> 8) as u8;
    }
    result
}

impl Layer {
    fn image(self, w: usize, h: usize) -> Arc<RenderImage> {
        let (samples, png) = ART[offset(self.sprite)..offset(self.sprite + 1)].split_at(PALETTE);
        let indices = image::load_from_memory_with_format(png, image::ImageFormat::Png)
            .expect("baked face indices")
            .into_luma8()
            .into_raw();
        debug_assert_eq!(indices.len(), w * h);
        let mut colors = [[0; 4]; 256];
        for (pixel, s) in colors.iter_mut().zip(samples.chunks_exact(7)) {
            // The Admiral's crown and ink edge keep their own colors.
            let [r, g, b] = match self.fill {
                Some(fill) if s[..3] != s[3..6] => fill.map(|v| shade(s, v)),
                _ => [s[0], s[1], s[2]],
            };
            *pixel = [b, g, r, s[6]];
        }
        let mut pixels = vec![[0u8; 4]; w * h];
        if self.tilt == 0 {
            for (pixel, &i) in pixels.iter_mut().zip(&indices) {
                *pixel = colors[i as usize];
            }
        } else {
            // Rotate about the layer center once. Step across each scanline
            // in fixed point. The transparent margin contains the corners.
            // Smooth the sharp edges of visors and flat bodies. Preserve
            // the original filtered texture only on the small sheet.
            let smooth = self.fill.is_none() || self.sprite < SHEET || self.sprite >= 3 * SHEET;
            let (sin, cos) = (self.tilt as f32).to_radians().sin_cos();
            let dx = (cos * 65536.).round() as i32;
            let dy = (sin * 65536.).round() as i32;
            for (row, line) in pixels.chunks_exact_mut(w).enumerate() {
                let x = 1 - w as i32;
                let y = 2 * row as i32 + 1 - h as i32;
                let mut u = ((w as i32 - 1) << 15) + (x * dx + y * dy) / 2;
                let mut v = ((h as i32 - 1) << 15) + (y * dx - x * dy) / 2;
                for pixel in line {
                    let col = (u >> 16) as usize;
                    let row = (v >> 16) as usize;
                    if col < w - 1 && row < h - 1 {
                        let i = row * w + col;
                        if smooth {
                            let x = ((u >> 8) & 255) as u16;
                            let y = ((v >> 8) & 255) as u16;
                            let top = mix(
                                colors[indices[i] as usize],
                                colors[indices[i + 1] as usize],
                                x,
                            );
                            let bottom = mix(
                                colors[indices[i + w] as usize],
                                colors[indices[i + w + 1] as usize],
                                x,
                            );
                            *pixel = mix(top, bottom, y);
                        } else {
                            let near = i + ((u >> 15) & 1) as usize + ((v >> 15) & 1) as usize * w;
                            *pixel = colors[indices[near] as usize];
                        }
                    }
                    u += dx;
                    v -= dy;
                }
            }
        }
        let image = RgbaImage::from_raw(w as u32, h as u32, pixels.into_flattened()).unwrap();
        Arc::new(RenderImage::new([Frame::new(image)]))
    }
}

#[derive(Default)]
struct Cache {
    images: HashMap<Layer, (u64, Arc<RenderImage>)>,
    tick: u64,
    pixels: usize,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::default();
}

impl Cache {
    fn get(
        &mut self,
        layer: Layer,
        w: usize,
        h: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Arc<RenderImage> {
        self.tick += 1;
        if let Some((used, image)) = self.images.get_mut(&layer) {
            *used = self.tick;
            return image.clone();
        }
        // Keep the original CPU pixel budget across both densities.
        while self.images.len() >= 192 || self.pixels + w * h > 192 * 160 * 160 {
            let oldest = *self
                .images
                .iter()
                .min_by_key(|(_, (used, _))| *used)
                .unwrap()
                .0;
            if let Some((_, image)) = self.images.remove(&oldest) {
                self.pixels -= image.as_bytes(0).unwrap().len() / 4;
                cx.drop_image(image, Some(window));
            }
        }
        let image = layer.image(w, h);
        self.pixels += w * h;
        self.images.insert(layer, (self.tick, image.clone()));
        image
    }
}

pub(super) fn paint(
    hash: Option<u32>,
    color: &str,
    finish: Finish,
    pose: Stance,
    crew: bool,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let unit = bounds.size.width / VIEW_SIDE;
    // Allow for rotation filtering before GPUI samples the image again.
    // Bounds already include Crew zoom. GPUI applies display scale at paint.
    let detailed = crew && f32::from(unit) * window.scale_factor() > 3.;
    let density = if detailed { 8 } else { 4 };
    let sheet = (3 * usize::from(detailed)
        + match finish {
            Finish::Flat => 0,
            Finish::Gummy => 1,
            Finish::Plush => 2,
        })
        * SHEET;
    let center = bounds.center();
    let k = pose.k() as f32;
    let side = pose.side as f32 * k;
    let up = if pose.up { k } else { 0. };
    let lean = if pose.lean { side } else { 0. };
    let head_scale = 1. - 0.03 * lean.abs();
    let front_scale = 1. - 0.08 * side.abs();
    let mut draw = |index: usize, tilt: i8, x: f32, y: f32, scale: f32| {
        let (w, h) = if index < VISORS { (40, 40) } else { (24, 14) };
        let layer = Layer {
            sprite: sheet + index,
            tilt,
            fill: (index < HEAD || index == CAP).then(|| fill_of(color)),
        };
        let image = CACHE.with(|c| {
            c.borrow_mut()
                .get(layer, w * density, h * density, window, cx)
        });
        let width = unit * (w as f32 * scale * head_scale);
        let height = unit * h as f32;
        let origin = point(
            center.x + unit * (0.45 * lean + x * head_scale) - width / 2.,
            center.y + unit * y - height / 2.,
        );
        let rect = Bounds::new(origin, size(width, height));
        let _ = window.paint_image(rect, rect, Corners::default(), image, 0, false);
    };
    let shut = usize::from(pose.shut);
    if let Some(h) = hash {
        let Features {
            shape,
            style,
            tilt,
            gap,
            look,
        } = Features::of(h);
        let x = f32::from(look) + 1.5 * side;
        let y = BODIES[shape].1 as f32 - 16. - up;
        let (sin, cos) = (tilt as f32).to_radians().sin_cos();
        draw(shape, tilt, 0., 0., 1.);
        draw(
            VISORS + (style * 3 + gap) * 2 + shut,
            tilt,
            x * cos - y * sin,
            x * sin + y * cos,
            front_scale,
        );
    } else {
        draw(HEAD, 0, 0., 0., 1.);
        draw(CAP, 0, 0.5 * lean, -0.5 * up, head_scale);
        draw(BUTTON_AND_VISOR + shut, 0, 1.5 * side, -up, front_scale);
    }
}
