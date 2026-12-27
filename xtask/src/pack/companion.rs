//! `cargo xtask pack companion`: builds Rimelight Companion in release mode and packs it with Velopack's `vpk`, as the other
//! apps are. The output folder (`target/companion-releases`) holds the installer, the update package and the feed files the
//! release workflow uploads. Windows only.

use std::process::{Command, ExitCode};

use super::media::{cargo_version, megabytes, run_step, stage_files, target_dir};
use crate::ffmpeg;

/// The `vpk` version this app packs with. It must equal the `velopack` crate that `rimelight_update` depends on.
const VPK_VERSION: &str = "1.3.39-g8d2844f";
/// The app's notices carry this name too (`companion_ui::online::APP_ID`): Velopack puts it on the shortcuts.
const PACK_ID: &str = "RimelightCompanion";
const MAIN_EXE: &str = "companion_desktop.exe";

const USAGE: &str = "\
usage: cargo xtask pack companion [--version <x.y.z>]
       cargo xtask pack companion vpk-version

  --version     must equal the version in apps/rimelight-companion/platforms/desktop/Cargo.toml (the default)
  vpk-version   print the Velopack CLI version the release workflow must install";

pub fn run(args: &[&str]) -> ExitCode {
    let result = match args {
        ["vpk-version"] => {
            println!("{VPK_VERSION}");
            Ok(())
        }
        [] => pack(None),
        ["--version", version] => pack(Some(version)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("FAILED: xtask pack companion: {err}");
            ExitCode::FAILURE
        }
    }
}

fn pack(expected: Option<&str>) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("Companion packaging is Windows only".into());
    }
    let app = ffmpeg::workspace_root()
        .join("apps")
        .join("rimelight-companion");
    let version = cargo_version(&app.join("platforms").join("desktop"))?;
    if let Some(expected) = expected.filter(|expected| *expected != version) {
        return Err(format!(
            "version {expected} doesn't match apps/rimelight-companion/platforms/desktop/Cargo.toml ({version}); bump it first"
        ));
    }
    let ffmpeg_dir = ffmpeg::ensure()?;
    let target = target_dir();
    run_step(
        "cargo build --release -p companion_desktop",
        Command::new("cargo").args(["build", "--release", "-p", "companion_desktop"]),
    )?;
    let stage = target.join("companion-stage");
    stage_files(MAIN_EXE, &target.join("release"), &ffmpeg_dir, &stage)?;

    // Only this version's files: an older one's would be uploaded with it.
    let out = target.join("companion-releases");
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|e| format!("clear {}: {e}", out.display()))?;
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("create {}: {e}", out.display()))?;
    let logo = app.join("assets").join("logo");
    run_step(
        "vpk pack",
        Command::new("vpk")
            .args(["pack", "--packId", PACK_ID, "--packVersion", &version])
            .args(["--packTitle", "Rimelight Companion"])
            .args(["--packAuthors", "Rimelight Entertainment"])
            .args(["--mainExe", MAIN_EXE, "--shortcuts", "Desktop,StartMenu"])
            .arg("--icon")
            .arg(logo.join("logo_color.ico"))
            .arg("--splashImage")
            .arg(logo.join("logo_splash.png"))
            .arg("--packDir")
            .arg(&stage)
            .arg("--outputDir")
            .arg(&out),
    )?;
    let setup = out.join(format!("{PACK_ID}-win-Setup.exe"));
    println!(
        "xtask pack companion: installer {} MB: {}",
        megabytes(&setup)?,
        setup.display()
    );
    Ok(())
}
