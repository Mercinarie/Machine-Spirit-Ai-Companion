//! Renders the icon SVGs in `icons/` to the PNG and ICO files the app uses:
//! `cargo run -p machine-spirit --example render_icons`.
//!
//! - `icon.ico` (16, 20, 24, 32, 40, 48, 64, 256) and the PNGs Tauri's config lists: the
//!   app and installer icon.
//! - `tray-<n>.png` and `tray-paused-<n>.png` for n in 16, 20, 24, 32, 40: the tray icon,
//!   picked at run time to match the screen's scale (20 px at 125%).
//! - `paused.ico`, for completeness.

use std::path::{Path, PathBuf};

const ICO_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
const TRAY_SIZES: [u32; 5] = [16, 20, 24, 32, 40];

fn render(svg: &Path, size: u32) -> Vec<u8> {
    let data = std::fs::read(svg).unwrap_or_else(|e| panic!("{}: {e}", svg.display()));
    let tree =
        resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).expect("svg parses");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).expect("pixmap");
    let s = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(s, s),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().expect("png encodes")
}

/// An ICO file whose entries are PNGs (supported since Windows Vista).
fn ico(entries: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for (size, png) in entries {
        let b = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[b, b, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in entries {
        out.extend_from_slice(png);
    }
    out
}

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("icons");
    let active = dir.join("machine-spirit.svg");
    let paused = dir.join("machine-spirit-paused.svg");
    let write = |name: &str, bytes: &[u8]| {
        std::fs::write(dir.join(name), bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        println!("wrote icons/{name} ({} bytes)", bytes.len());
    };
    for (svg, ico_name) in [(&active, "icon.ico"), (&paused, "paused.ico")] {
        let entries: Vec<_> = ICO_SIZES.iter().map(|&n| (n, render(svg, n))).collect();
        write(ico_name, &ico(&entries));
    }
    write("32x32.png", &render(&active, 32));
    write("128x128.png", &render(&active, 128));
    write("128x128@2x.png", &render(&active, 256));
    write("icon.png", &render(&active, 512));
    for n in TRAY_SIZES {
        write(&format!("tray-{n}.png"), &render(&active, n));
        write(&format!("tray-paused-{n}.png"), &render(&paused, n));
    }
}
