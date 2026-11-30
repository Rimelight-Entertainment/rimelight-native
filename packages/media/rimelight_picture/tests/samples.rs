//! Format-coverage tests against the shared samples in `packages/media/samples/`.
//! Each test loads one sample file and asserts the result is non-empty / non-trivial.

use rimelight_picture::{AnimationLimits, load, load_animation, load_animation_bytes};

fn sample(name: &str) -> std::path::PathBuf {
    std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../samples")).join(name)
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
    // The shared sample is a still GIF, so the animation is built here: two frames of 200 ms.
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for shade in [0u8, 255] {
            let buf = image::RgbaImage::from_pixel(4, 4, image::Rgba([shade, shade, shade, 255]));
            let delay = image::Delay::from_numer_denom_ms(200, 1);
            encoder
                .encode_frame(image::Frame::from_parts(buf, 0, 0, delay))
                .expect("encode GIF frame");
        }
    }
    let anim = load_animation_bytes(&bytes, &AnimationLimits::default()).expect("GIF animation");
    assert_eq!(anim.frames.len(), 2);
    assert!(
        anim.frames.iter().all(|(_, ms)| *ms == 200),
        "a GIF frame lost its duration"
    );
    // The still sample is not an animation, but loads as a picture.
    assert!(load_animation(&sample("sample.gif")).is_none());
    assert!(load(&sample("sample.gif")).is_ok_and(|p| p.w > 0 && p.h > 0));
}
