use std::path::Path;
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask dev <space|media|personal> [cargo-run-args...]

apps:
  space       run rimelight-space in dev
  media       run rimelight-media in dev
  personal    build the Worker bundle into target/debug/worker, then run rimelight-personal in dev";

pub fn run(args: &[&str]) -> ExitCode {
    let Some((&app, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    let package = match app {
        "space" => "rimelight-space",
        "media" => "rimelight-media",
        "personal" => {
            if let Err(err) = prepare_personal_worker() {
                eprintln!("FAILED: {err}");
                return ExitCode::FAILURE;
            }
            "rimelight-personal"
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let mut cmd = Command::new("cargo");
    cmd.arg("run").arg("-p").arg(package).args(rest);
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

    let out_dir = root.join("target").join("debug").join("worker");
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
