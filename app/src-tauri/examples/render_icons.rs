//! Renders the icon SVGs in `icons/` to the PNG and ICO files the app uses:
//! `cargo run -p machine-spirit --example render_icons`.
//!
//! - `icon.ico` (16, 20, 24, 32, 40, 48, 64, 256) and the PNGs Tauri's config lists: the
//!   app and installer icon.
//! - `tray-<n>.png` and `tray-paused-<n>.png` for n in 16, 20, 24, 32, 40: the tray icon,
//!   picked at run time to match the screen's scale (20 px at 125%).
//! - `paused.ico`, for completeness.
//! - `nsis/header.bmp` (150x57) and `nsis/sidebar.bmp` (164x314) from `nsis/*.svg`: the
//!   installer's pictures, as 24-bit BMPs (what NSIS takes).

use std::path::{Path, PathBuf};

const ICO_SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];
const TRAY_SIZES: [u32; 5] = [16, 20, 24, 32, 40];

/// An SVG at its own size, as a 24-bit bottom-up BMP (the SVGs are opaque).
fn bmp(svg: &Path) -> Vec<u8> {
    let data = std::fs::read(svg).unwrap_or_else(|e| panic!("{}: {e}", svg.display()));
    let tree =
        resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).expect("svg parses");
    let (w, h) = (tree.size().width() as u32, tree.size().height() as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).expect("pixmap");
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    let row = (w * 3).div_ceil(4) * 4;
    let size = 54 + row * h;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // no compression
    out.extend_from_slice(&(row * h).to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes()); // 72 dpi
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for y in (0..h).rev() {
        let start = out.len();
        for x in 0..w {
            let p = pixmap.pixel(x, y).expect("pixel").demultiply();
            out.extend_from_slice(&[p.blue(), p.green(), p.red()]);
        }
        out.resize(start + row as usize, 0);
    }
    out
}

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
    let nsis = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("nsis");
    for name in ["header", "sidebar"] {
        let bytes = bmp(&nsis.join(format!("{name}.svg")));
        std::fs::write(nsis.join(format!("{name}.bmp")), &bytes)
            .unwrap_or_else(|e| panic!("{name}.bmp: {e}"));
        println!("wrote nsis/{name}.bmp ({} bytes)", bytes.len());
    }
}
