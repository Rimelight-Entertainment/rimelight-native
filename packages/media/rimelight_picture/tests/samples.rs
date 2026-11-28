//! Format-coverage tests against the shared samples in `packages/media/samples/`.
//! Each test loads one sample file and asserts the result is non-empty / non-trivial.

use rimelight_picture::{load, load_animation};

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples")).join(name)
}

// ── Raster images ──────────────────────────────────────────────────────────────

#[test]
fn png_loads() {
    let p = load(&sample("sample.png")).expect("PNG");
    assert!(p.w > 0 && p.h > 0 && !p.rgba.is_empty());
}

#[test]
fn jpg_loads() {
    let p = load(&sample("sample.jpg")).expect("JPEG");
    assert!(p.w > 0 && p.h > 0);
}

#[test]
fn webp_loads() {
    let p = load(&sample("sample.webp")).expect("WebP");
    assert!(p.w > 0 && p.h > 0);
}

#[test]
fn bmp_loads() {
    let p = load(&sample("sample.bmp")).expect("BMP");
    assert!(p.w > 0 && p.h > 0);
}

#[test]
fn ico_loads() {
    let p = load(&sample("sample.ico")).expect("ICO");
    assert!(p.w > 0 && p.h > 0);
}

// ── Animation ──────────────────────────────────────────────────────────────────

#[test]
fn gif_has_frames() {
    let anim = load_animation(&sample("sample.gif")).expect("GIF animation");
    assert!(!anim.frames.is_empty(), "GIF had no frames");
    // Every frame should have a positive display duration.
    assert!(
        anim.frames.iter().all(|(_, ms)| *ms > 0),
        "a GIF frame has zero duration"
    );
}
