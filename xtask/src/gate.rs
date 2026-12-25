//! `cargo xtask gate targets`: `cargo check` for every target that is installed locally.
//!
//! Host and wasm32 run whenever their rustup target is present. Android runs through cargo-ndk only when both
//! cargo-ndk and the aarch64 Android target are installed. Anything missing is skipped with a message, so the
//! gate never silently passes a target it did not check.
//!
//! `cargo xtask gate slint`: compiles every app's Slint and fails on any diagnostic the compiler reports. The build
//! script only prints errors and warnings, so the compiler's info-level lints (a binding set to its default value, for
//! one) never reached a build; `slint-viewer` prints all of them, so it is the check. Each app's library paths come from
//! its build.rs, so the check reads the same map the build uses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::run_step;

const WASM_TARGET: &str = "wasm32-unknown-unknown";
const ANDROID_TARGET: &str = "aarch64-linux-android";

/// The windows whose Slint the gate compiles: the directory with the build.rs and slint-project.json of each.
const SLINT_APPS: [&str; 5] = [
    "apps/rimelight-space/crates/space_ui_slint",
    "apps/rimelight-personal/crates/rimelight_personal_ui_slint",
    "apps/rimelight-companion/crates/companion_ui_slint",
    "apps/rimelight-companion/crates/companion_overlay_slint",
    "apps/rimelight-media/apps/desktop",
];

/// What every `--workspace` step selects. Video is Windows-only for now (decision 0046: FFmpeg bindings are checked in for
/// Windows alone), and Rimelight Media is built around it, so other hosts leave that app out until they are a target.
#[cfg(windows)]
const WORKSPACE: &[&str] = &["--workspace"];
#[cfg(not(windows))]
const WORKSPACE: &[&str] = &["--workspace", "--exclude", "media_desktop"];

/// Runs `cargo <command>` over [`WORKSPACE`], with `rest` after it.
fn run_workspace(command: &str, rest: &[&str]) -> ExitCode {
    let args: Vec<&str> = [command]
        .into_iter()
        .chain(WORKSPACE.iter().copied())
        .chain(rest.iter().copied())
        .collect();
    run_step(&format!("cargo {}", args.join(" ")), "cargo", &args)
}

pub fn run(args: &[&str]) -> ExitCode {
    match args {
        ["quick"] => quick(),
        ["test"] => test(),
        ["targets"] => targets(),
        ["slint"] => slint(),
        _ => {
            eprintln!("usage: cargo xtask gate <quick|test|targets|slint>");
            ExitCode::from(2)
        }
    }
}

fn quick() -> ExitCode {
    if slint() != ExitCode::SUCCESS {
        return ExitCode::FAILURE;
    }
    if run_step(
        "cargo fmt --all --check",
        "cargo",
        &["fmt", "--all", "--check"],
    ) != ExitCode::SUCCESS
    {
        return ExitCode::FAILURE;
    }
    run_workspace("clippy", &["--all-targets", "--", "-D", "warnings"])
}

fn test() -> ExitCode {
    if quick() != ExitCode::SUCCESS {
        return ExitCode::FAILURE;
    }
    // Every step selects the same packages, so all of them share one dependency build (decision 0043).
    // `--lib --bins --tests` leaves out the examples.
    if run_workspace(
        "test",
        &["--lib", "--bins", "--tests", "--", "--test-threads=1"],
    ) != ExitCode::SUCCESS
    {
        return ExitCode::FAILURE;
    }
    run_workspace("test", &["--doc"])
}

fn targets() -> ExitCode {
    let installed = installed_rustup_targets();
    let mut failed = false;
    let mut checked = Vec::new();
    let mut skipped = Vec::new();

    // Host: the whole workspace for the toolchain's default target.
    if run_workspace("check", &[]) == ExitCode::SUCCESS {
        checked.push("host");
    } else {
        failed = true;
    }

    // wasm32: the web shell, the same crate CI builds with trunk.
    match &installed {
        Some(list) if list.iter().any(|t| t == WASM_TARGET) => {
            if run_step(
                "cargo check -p rimelight_web --target wasm32-unknown-unknown",
                "cargo",
                &["check", "-p", "rimelight_web", "--target", WASM_TARGET],
            ) == ExitCode::SUCCESS
            {
                checked.push("wasm32");
            } else {
                failed = true;
            }
        }
        _ => skipped.push(format!(
            "wasm32: target {WASM_TARGET} is not installed (rustup target add {WASM_TARGET})"
        )),
    }

    // Android: cargo-ndk check for arm64-v8a, the ABI CI builds.
    let has_ndk = cargo_ndk_available();
    let has_android = installed
        .as_ref()
        .is_some_and(|list| list.iter().any(|t| t == ANDROID_TARGET));
    if has_ndk && has_android {
        if run_step(
            "cargo ndk -t arm64-v8a check -p rimelight_android",
            "cargo",
            &["ndk", "-t", "arm64-v8a", "check", "-p", "rimelight_android"],
        ) == ExitCode::SUCCESS
        {
            checked.push("android (arm64-v8a)");
        } else {
            failed = true;
        }
    } else {
        let mut reasons = Vec::new();
        if !has_ndk {
            reasons.push("cargo-ndk is not installed (cargo install cargo-ndk)".to_string());
        }
        if !has_android {
            reasons.push(format!(
                "target {ANDROID_TARGET} is not installed (rustup target add {ANDROID_TARGET})"
            ));
        }
        skipped.push(format!("android: {}", reasons.join("; ")));
    }

    println!();
    println!("xtask gate targets summary");
    println!("  checked: {}", list_or_none(&checked));
    for skip in &skipped {
        println!("  SKIPPED {skip}");
    }
    if installed.is_none() {
        println!("  note: could not read installed rustup targets; wasm and android were skipped");
    }

    if failed {
        eprintln!("xtask gate targets: FAILED");
        return ExitCode::FAILURE;
    }
    println!("xtask gate targets: passed");
    ExitCode::SUCCESS
}

/// Lists the installed targets of the active toolchain, or `None` when rustup cannot be queried.
fn installed_rustup_targets() -> Option<Vec<String>> {
    let output = Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Some(text.lines().map(|line| line.trim().to_string()).collect())
}

fn cargo_ndk_available() -> bool {
    Command::new("cargo")
        .args(["ndk", "--version"])
        .output()
        .is_ok_and(|out| out.status.success())
}

fn list_or_none(items: &[&str]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

/// Compiles every app's Slint with `slint-viewer` and fails on any diagnostic other than the experimental-features notice.
/// A diagnostic is any line that starts with `info:`, `warning:` or `error:`. The viewer's own stop after compiling (it
/// cannot display a system tray icon) is not a diagnostic, so its exit status is not read.
fn slint() -> ExitCode {
    let root = match std::env::current_dir() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("slint: no working directory: {err}");
            return ExitCode::FAILURE;
        }
    };
    let crates = match crate_dirs(&root) {
        Ok(map) => map,
        Err(err) => {
            eprintln!("slint: {err}");
            return ExitCode::FAILURE;
        }
    };
    let png = std::env::temp_dir().join("rimelight-slint-check.png");
    let mut failed = false;
    for app in SLINT_APPS {
        let dir = root.join(app);
        let build = match std::fs::read_to_string(dir.join("build.rs")) {
            Ok(text) => text,
            Err(err) => {
                eprintln!("slint: {app}: no build.rs: {err}");
                failed = true;
                continue;
            }
        };
        let libs = library_paths(&strip_comments(&build), &crates, &dir);
        let mut args: Vec<String> = Vec::new();
        for (name, path) in &libs {
            args.push("-L".into());
            args.push(format!("{name}={}", path.display()));
        }
        println!("==> slint: {app} ({} libraries)", libs.len());
        let output = Command::new("slint-viewer")
            .arg(dir.join("slint-project.json"))
            .args(&args)
            .arg("--screenshot")
            .arg(&png)
            .args(["--size", "1280x800"])
            .output();
        let output = match output {
            Ok(out) => out,
            Err(err) => {
                eprintln!(
                    "slint: cannot run slint-viewer (install it with `cargo install slint-viewer`): {err}"
                );
                return ExitCode::FAILURE;
            }
        };
        let stderr = String::from_utf8_lossy(&output.stderr);
        let diagnostics: Vec<&str> = stderr
            .lines()
            .map(str::trim_end)
            .filter(|line| {
                (line.starts_with("info:")
                    || line.starts_with("warning:")
                    || line.starts_with("error:"))
                    && !line.contains("experimental features")
            })
            .collect();
        // Location lines (`  --> file:line:col`) follow their diagnostic, so print the whole stderr for a failing app.
        if !diagnostics.is_empty() {
            failed = true;
            eprintln!("{stderr}");
            eprintln!(
                "slint: {app}: {} diagnostic(s), see above",
                diagnostics.len()
            );
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Every crate in the dependency graph, by its name with `-` as `_`, mapped to its directory (`cargo metadata`).
fn crate_dirs(root: &Path) -> Result<BTreeMap<String, PathBuf>, String> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|err| format!("cannot run cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err("cargo metadata failed".into());
    }
    let meta: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("cargo metadata output: {err}"))?;
    let mut map = BTreeMap::new();
    for pkg in meta["packages"].as_array().into_iter().flatten() {
        let (Some(name), Some(manifest)) = (pkg["name"].as_str(), pkg["manifest_path"].as_str())
        else {
            continue;
        };
        if let Some(dir) = Path::new(manifest).parent() {
            map.insert(name.replace('-', "_"), dir.to_path_buf());
        }
    }
    Ok(map)
}

/// The text with `//` comments removed, so a commented-out library never counts.
fn strip_comments(text: &str) -> String {
    text.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The library map of an app's build.rs, as `(library name, directory)`. Three shapes are read: a crate's `UI_DIR` with
/// its name (`"name".to_owned(), PathBuf::from(crate::UI_DIR)`, or the tuple `("name", crate::UI_DIR)`), and a path under
/// the app's manifest (`"name".to_owned(), PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("rel")`). Personal's feature
/// pages are registered as `rimelight_personal_feature_<page>`, so that prefix is added to them here.
fn library_paths(
    build: &str,
    crates: &BTreeMap<String, PathBuf>,
    app_dir: &Path,
) -> BTreeMap<String, PathBuf> {
    let mut libs = BTreeMap::new();
    // Every `"literal"` in order, with its byte position, so the name before a path is the nearest one.
    let literals: Vec<(usize, &str)> = {
        let mut out = Vec::new();
        let mut rest = build;
        let mut offset = 0;
        while let Some(open) = rest.find('"') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('"') else { break };
            out.push((offset + open, &after[..close]));
            let consumed = open + 1 + close + 1;
            offset += consumed;
            rest = &rest[consumed..];
        }
        out
    };
    // The name is the nearest literal before `at`, skipping the `"CARGO_MANIFEST_DIR"` literal itself.
    let nearest = |at: usize| {
        literals
            .iter()
            .rev()
            .find(|(pos, text)| *pos < at && *text != "CARGO_MANIFEST_DIR")
            .map(|(_, text)| *text)
    };

    for (at, _) in build.match_indices("::UI_DIR") {
        // The identifier before `::UI_DIR` is the crate, read backwards and then put back in order.
        let mut reversed: Vec<char> = build[..at]
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        reversed.reverse();
        let crate_name: String = reversed.into_iter().collect();
        let Some(dir) = crates.get(&crate_name) else {
            continue;
        };
        let start = at - crate_name.len();
        let Some(name) = nearest(start) else { continue };
        // Personal's feature pages are registered by their page name (`("focus", ...)`), and build.rs adds the prefix.
        let name = if crate_name.starts_with("rimelight_personal_feature_")
            && !name.starts_with("rimelight_personal_feature_")
        {
            format!("rimelight_personal_feature_{name}")
        } else {
            name.to_string()
        };
        libs.insert(name, dir.join("ui"));
    }

    for (at, _) in build.match_indices("CARGO_MANIFEST_DIR") {
        let Some(name) = nearest(at) else { continue };
        let after = &build[at..];
        let Some(join) = after.find(".join(\"") else {
            continue;
        };
        let rest = &after[join + ".join(\"".len()..];
        let Some(end) = rest.find('"') else { continue };
        libs.insert(name.to_string(), app_dir.join(&rest[..end]));
    }
    libs
}
