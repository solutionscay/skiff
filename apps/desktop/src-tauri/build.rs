use std::fs;
use std::path::Path;

fn main() {
    // Both generate_context! and the bundler read these paths. GPUI uses the color originals.
    fs::create_dir_all("classic-icons").unwrap();
    for name in ["32x32.png", "128x128.png", "128x128@2x.png"] {
        classic_icon(name, name);
    }
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos" {
        // Tauri builds the ICNS from the PNGs and their @2x density markers.
        classic_icon("icon.png", "512x512.png");
        classic_icon("source.png", "512x512@2x.png");
    }
    tauri_build::build()
}

fn classic_icon(source: &str, name: &str) {
    println!("cargo:rerun-if-changed=icons/{source}");
    println!("cargo:rerun-if-changed=classic-icons/{name}");
    let mut decoder = png::Decoder::new(fs::File::open(Path::new("icons").join(source)).unwrap());
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);

    // Integer Rec. 601 luma, with the original alpha.
    for pixel in pixels.chunks_exact_mut(4) {
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(u32::from);
        pixel[..3].fill(((299 * r + 587 * g + 114 * b + 500) / 1000) as u8);
    }

    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, info.width, info.height);
    encoder.set_color(info.color_type);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    let path = Path::new("classic-icons").join(name);
    if fs::read(&path).ok().as_ref() != Some(&bytes) {
        fs::write(path, bytes).unwrap();
    }
}
