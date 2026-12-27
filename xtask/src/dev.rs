use std::path::Path;
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask dev <space|media|personal|companion> [cargo-run-args...]

apps:
  Every app runs with Slint live preview (.slint edits reload in the running app without a rebuild), built in
  target/dev so tests, clippy and the gate keep their compiled-UI build in target/debug.

  space       run rimelight-space in dev
  media       run rimelight-media in dev
  companion   run rimelight-companion in dev
  personal    build the Worker bundle into target/dev/debug/worker, then run rimelight-personal in dev";

pub fn run(args: &[&str]) -> ExitCode {
    let Some((&app, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let package = match app {
        "space" => "space_desktop",
        "media" => "media_desktop",
        "companion" => "companion_desktop",
        "personal" => {
            if let Err(err) = prepare_personal_worker() {
                eprintln!("FAILED: {err}");
                return ExitCode::FAILURE;
            }
            "personal_desktop"
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    launch(package, rest)
}

/// `cargo xtask gallery`: the component gallery. Its flags (`--story`, `--theme`, ...) are passed on to it.
pub fn gallery(args: &[&str]) -> ExitCode {
    let args: Vec<&str> = std::iter::once("--").chain(args.iter().copied()).collect();
    launch("rimelight_gallery", &args)
}

fn launch(package: &str, args: &[&str]) -> ExitCode {
    // Live preview: slint-build generates a thin wrapper that loads the .slint files through the interpreter at
    // runtime and reloads them on save, instead of compiling the generated Rust. A markup edit needs no rebuild.
    // The interpreter reads the experimental features from the environment, not from slint-project.json, so the
    // `interface` contexts in the design crate's slots.slint only compile when it is set here.
    let mut cmd = Command::new("cargo");
    cmd.env("SLINT_LIVE_PREVIEW", "1")
        .env(
            "SLINT_ENABLE_EXPERIMENTAL_FEATURES",
            "named-slots,interfaces",
        )
        .arg("run")
        .arg("-p")
        .arg(package)
        .arg("--features")
        .arg("slint/live-preview")
        .arg("--target-dir")
        .arg(dev_target_dir())
        .args(args);
    println!("==> running {package}");
    match cmd.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("FAILED: {package} exited with {status}");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("FAILED: could not start cargo run for {package}: {err}");
            ExitCode::FAILURE
        }
    }
}

fn prepare_personal_worker() -> Result<(), String> {
    let root = crate::ffmpeg::workspace_root();
    let mail = root.join("packages").join("mail");
    if !mail.join("node_modules").exists() {
        run_pnpm(
            "install @rimelight/mail packages",
            &mail,
            &["install", "--frozen-lockfile"],
        )?;
    }

    let worker = root.join("apps").join("rimelight-personal").join("worker");
    if !worker.join("node_modules").exists() {
        run_pnpm(
            "install worker packages",
            &worker,
            &["install", "--frozen-lockfile"],
        )?;
    }

    let out_dir = dev_target_dir().join("debug").join("worker");
    let out_dir_str = out_dir.to_string_lossy().into_owned();
    run_pnpm(
        "build the worker bundle",
        &worker,
        &[
            "exec",
            "wrangler",
            "deploy",
            "--config",
            "wrangler.bundle.jsonc",
            "--dry-run",
            "--outdir",
            &out_dir_str,
        ],
    )
}

fn run_pnpm(label: &str, dir: &Path, args: &[&str]) -> Result<(), String> {
    println!("==> {label}");
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg("pnpm");
        c
    } else {
        Command::new("pnpm")
    };
    let status = cmd
        .current_dir(dir)
        .args(args)
        .status()
        .map_err(|e| format!("{label}: could not start pnpm: {e}"))?;
    if !status.success() {
        return Err(format!("{label}: exited with {status}"));
    }
    Ok(())
}

/// The target folder of `xtask dev`. Live preview changes how slint-build generates the UI crates, so sharing
/// target/debug with tests and the gate would recompile the whole UI each time you switch between them.
fn dev_target_dir() -> std::path::PathBuf {
    crate::ffmpeg::workspace_root().join("target").join("dev")
}
