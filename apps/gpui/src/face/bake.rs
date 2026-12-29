//! Bake the expensive SVG filters once, at the desktop's four pixels per
//! unit. Run the ignored face::bake::atlas test to regenerate the asset.
use super::{
    BODIES, EYES, Finish, Stance, VISOR_LIGHT, admiral_parts, body, body_gradient, document, eye,
    fill_of, filter_of, hex, visor,
};
use gpui::SvgRenderer;
use std::sync::Arc;

// A single index per pixel. Split the palette along its widest channel,
// including alpha. Keep transparent pixels in a separate bucket.
fn palette(pixels: &[[u8; 7]], out: &mut Vec<u8>) {
    let mut indices = vec![0; pixels.len()];
    let mut groups = vec![
        (0..pixels.len())
            .filter(|&i| pixels[i][6] != 0)
            .collect::<Vec<usize>>(),
    ];
    for _ in 0..8 {
        let mut next = Vec::new();
        for mut group in groups {
            let mut lo = [255; 7];
            let mut hi = [0; 7];
            for &i in &group {
                for c in 0..7 {
                    lo[c] = lo[c].min(pixels[i][c]);
                    hi[c] = hi[c].max(pixels[i][c]);
                }
            }
            let c = (0..7).max_by_key(|&c| hi[c] - lo[c]).unwrap();
            let mid = lo[c].midpoint(hi[c]);
            if hi[c] != lo[c] && next.len() < 254 {
                let left = group.extract_if(.., |&mut i| pixels[i][c] <= mid).collect();
                next.push(left);
            }
            next.push(group);
        }
        groups = next;
    }
    let mut colors = [[0u8; 7]; 256];
    for (k, group) in groups.iter().enumerate() {
        let mut sum = [0usize; 7];
        for &i in group {
            indices[i] = (k + 1) as u8;
            for c in 0..7 {
                sum[c] += pixels[i][c] as usize;
            }
        }
        colors[k + 1] = sum.map(|n| ((n + group.len() / 2) / group.len()) as u8);
    }
    out.extend_from_slice(colors.as_flattened());
    out.extend(indices);
}

#[test]
#[ignore = "regenerates face/atlas.bin"]
fn atlas() {
    let renderer = SvgRenderer::new(Arc::new(()));
    let mut out = Vec::new();
    let mut bake = |w: usize, h: usize, svg: &dyn Fn(&str) -> String| {
        // RGB are independent in the body and band filters. Two renders
        // sample six channel levels after fill_of: 0, 60, 120, 180, 200, 217.
        let render = |color| {
            let svg = for_gpui(&svg(color));
            renderer.render_single_frame(svg.as_bytes(), 1.).unwrap()
        };
        let a = render("#00468d");
        let b = render("#d4ebff");
        let a = a.as_bytes(0).unwrap();
        let b = b.as_bytes(0).unwrap();
        assert_eq!(a.len(), 256 * 256 * 4);
        let mut pixels = Vec::new();
        for y in (128 - h / 2)..(128 + h / 2) {
            for x in (128 - w / 2)..(128 + w / 2) {
                let i = (y * 256 + x) * 4;
                pixels.push([a[i + 2], a[i + 1], a[i], b[i + 2], b[i + 1], b[i], a[i + 3]]);
            }
        }
        palette(&pixels, &mut out);
    };
    for finish in [Finish::Flat, Finish::Gummy, Finish::Plush] {
        for (shape, _) in BODIES {
            bake(160, 160, &|color| {
                let fill = fill_of(color);
                let defs = format!("{}{}", body_gradient(fill, finish), filter_of(finish));
                document(&defs, &body(shape, &hex(fill), finish))
            });
        }
        for part in 0..4 {
            bake(160, 160, &|color| {
                let pose = Stance {
                    shut: part == 3,
                    ..Stance::default()
                };
                let (defs, head, cap, front) = admiral_parts(color, finish, pose);
                document(
                    &defs,
                    match part {
                        0 => &head,
                        1 => &cap,
                        _ => &front,
                    },
                )
            });
        }
        for (style, dims) in EYES.into_iter().enumerate() {
            for gap in [4.5, 5.5, 6.5] {
                for shut in [false, true] {
                    bake(96, 56, &|_| {
                        let pose = Stance {
                            shut,
                            ..Stance::default()
                        };
                        let drawing = format!(
                            r##"{}<g fill="#fff"{}><g transform="translate({} 16)">{}</g><g transform="translate({} 16)">{}</g></g>"##,
                            visor(16., 16., gap, dims, finish),
                            pose.eyes(16. + dims.2),
                            16. - gap,
                            eye(style, -1),
                            16. + gap,
                            eye(style, 1)
                        );
                        document(VISOR_LIGHT, &drawing)
                    });
                }
            }
        }
    }
    std::fs::write("src/face/atlas.bin", out).unwrap();
}

/// How much finer than its number the fur's noise is drawn. The desktop
/// app's web view draws the noise for each pixel of its 256px picture, four
/// to a face unit; resvg draws it for each unit.
const NOISE: f32 = 4.;

fn for_gpui(svg: &str) -> String {
    // GPUI doubles both dimensions and returns BGRA.
    let side = 128;
    let svg = svg.replacen(
        "width=\"64\" height=\"64\"",
        &format!("width=\"{side}\" height=\"{side}\""),
        1,
    );
    // Every `baseFrequency`, one or two numbers, times NOISE.
    let mut out = String::with_capacity(svg.len() + 256);
    let mut rest = svg.as_str();
    const KEY: &str = "baseFrequency=\"";
    while let Some(at) = rest.find(KEY) {
        let (head, tail) = rest.split_at(at + KEY.len());
        out.push_str(head);
        let end = tail.find('"').unwrap_or(0);
        let scaled: Vec<String> = tail[..end]
            .split_whitespace()
            .map(|n| {
                n.parse::<f32>()
                    .map_or(n.to_owned(), |v| (v * NOISE).to_string())
            })
            .collect();
        out.push_str(&scaled.join(" "));
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}
