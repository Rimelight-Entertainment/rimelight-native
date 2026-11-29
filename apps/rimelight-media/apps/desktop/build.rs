use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let libraries = HashMap::from([
        (
            "rimelight_design".to_string(),
            PathBuf::from(rimelight_design::UI_DIR),
        ),
        (
            "rimelight_ui".to_string(),
            PathBuf::from(rimelight_ui::UI_DIR),
        ),
    ]);
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths(libraries);
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint markup compiles");
    delay_load_ffmpeg();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=../../assets/logo/logo_color.ico");
        let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
        let mut parts: Vec<String> = version
            .split(['.', '-'])
            .take(3)
            .map(str::to_string)
            .collect();
        parts.resize(3, "0".into());
        let commas = format!("{},{},{},0", parts[0], parts[1], parts[2]);
        let manifest = std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_default()
            .replace('\\', "/");
        let rc = format!(
            r#"1 ICON "{manifest}/../../assets/logo/logo_color.ico"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Rimelight Entertainment"
            VALUE "FileDescription", "Rimelight Media"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "rimelight-media"
            VALUE "OriginalFilename", "rimelight-media.exe"
            VALUE "ProductName", "Rimelight Media"
            VALUE "ProductVersion", "{version}"
            VALUE "LegalCopyright", "Rimelight Entertainment"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
        );
        let out =
            std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("app.rc");
        std::fs::write(&out, rc).expect("write app.rc");
        embed_resource::compile(&out, embed_resource::NONE)
            .manifest_optional()
            .expect("the resources compile");
    }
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
