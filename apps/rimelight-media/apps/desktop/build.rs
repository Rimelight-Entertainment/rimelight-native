use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    // Slint 1.19's compiler recurses deeper than the default build-script stack on Windows for this UI.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(compile_slint)
        .unwrap()
        .join()
        .unwrap();
    delay_load_ffmpeg();
    rimelight_build::embed_windows_app_resources(
        "Rimelight Media",
        "rimelight-media",
        "rimelight-media.exe",
        "../../assets/logo/logo_color.ico",
    );
}

fn compile_slint() {
    // The project file sets the edition and the experimental features, and names the entry (ui/app.slint).
    println!("cargo::rerun-if-changed=slint-project.json");
    let libraries = HashMap::from([
        (
            "rimelight_design".to_string(),
            PathBuf::from(rimelight_design::UI_DIR),
        ),
        (
            "rimelight_ui".to_string(),
            PathBuf::from(rimelight_ui::UI_DIR),
        ),
        (
            "rimelight_shell".to_string(),
            PathBuf::from(rimelight_shell::UI_DIR),
        ),
    ]);
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths(libraries);
    slint_build::compile_with_config("slint-project.json", config)
        .expect("the Slint markup compiles");
}

/// The FFmpeg libraries Rimelight Media uses (no avdevice, no avfilter).
pub const SHIPPED: &[&str] = &[
    "avcodec-",
    "avformat-",
    "avutil-",
    "swresample-",
    "swscale-",
];

/// On MSVC the FFmpeg DLLs are delay-loaded: the process starts without them and Windows loads each one at its first
/// call (most sessions never open a video or a sound file). The names come from the same bin folder as the copies.
/// The exe folder stays on the default search path, so no SetDllDirectory is needed.
/// `DEP_FFMPEG_FFMPEG_DIR` is the FFmpeg folder the ffmpeg-sys-next build script found (`ffmpeg/current`).
fn delay_load_ffmpeg() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    println!("cargo:rustc-link-lib=delayimp");
    let Some(dir) = std::env::var_os("DEP_FFMPEG_FFMPEG_DIR").map(PathBuf::from) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir.join("bin")) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".dll") && SHIPPED.iter().any(|s| lower.starts_with(s)) {
            println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{name}");
        }
    }
}
