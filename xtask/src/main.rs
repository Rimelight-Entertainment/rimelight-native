mod dev;
mod ffmpeg;
mod gate;
mod pack;

use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  dev             run an app in dev: space | media | personal | companion (see `cargo xtask dev`)
  gate quick      cargo fmt --check, clippy -D warnings
  gate test       gate quick, then cargo test --workspace (lib, bins, tests, one thread), then doc tests
  gate targets    cargo check for installed targets: host, wasm32, android (cargo-ndk)
  ffmpeg          fetch the pinned FFmpeg build the apps link against into ffmpeg/current (Windows, once per machine)
  test            cargo nextest run --workspace; args after `--` go to nextest (see `cargo xtask test`)
  pack            build and package an app: space | media | personal (see `cargo xtask pack`)
  routes [app]    draw the pages of one app (or all) as a graph and open it
  gallery         open the component gallery with live preview";

const TEST_USAGE: &str = "\
usage: cargo xtask test [--doc] [--exclude <crate>]... [-- <cargo-nextest-run-args...>]

  --doc              also run cargo test --workspace --doc
  --exclude <crate>  leave a crate out of both runs (repeatable; also --exclude=<crate>)
  -- <args>          forwarded to cargo nextest run, e.g. -- -E 'package(foo)'";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["dev", rest @ ..] => dev::run(rest),
        ["gallery", rest @ ..] => dev::gallery(rest),
        ["gate", rest @ ..] => gate::run(rest),
        ["ffmpeg", rest @ ..] => ffmpeg::run(rest),
        ["test", rest @ ..] => run_test(rest),
        ["pack", rest @ ..] => pack::run(rest),
        // Its own package, so xtask does not build the apps' crates.
        ["routes", rest @ ..] => {
            let mut args = vec!["run", "-p", "route_map"];
            // Build only the pages of the app asked for. An unknown name builds them all, so the tool can list them.
            match rest.iter().find(|arg| !arg.starts_with('-')) {
                Some(&app @ ("space" | "personal" | "companion" | "media")) => {
                    args.extend(["--no-default-features", "--features", app]);
                }
                Some(&"website") => args.push("--no-default-features"),
                _ => {}
            }
            args.push("--");
            args.extend_from_slice(rest);
            run_step("route map", "cargo", &args)
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run_test(args: &[&str]) -> ExitCode {
    let (own, passthrough): (&[&str], &[&str]) = match args.iter().position(|arg| *arg == "--") {
        Some(split) => (&args[..split], &args[split + 1..]),
        None => (args, &[]),
    };

    let mut doc = false;
    let mut excludes: Vec<&str> = Vec::new();
    let mut iter = own.iter();
    while let Some(&arg) = iter.next() {
        match arg {
            "--doc" => doc = true,
            "--exclude" => match iter.next() {
                Some(&krate) => excludes.push(krate),
                None => {
                    eprintln!("{TEST_USAGE}");
                    return ExitCode::from(2);
                }
            },
            other => match other.strip_prefix("--exclude=") {
                Some(krate) => excludes.push(krate),
                None => {
                    eprintln!("{TEST_USAGE}");
                    return ExitCode::from(2);
                }
            },
        }
    }

    let mut exclude_args: Vec<&str> = Vec::new();
    for &krate in &excludes {
        exclude_args.push("--exclude");
        exclude_args.push(krate);
    }

    let mut nextest_args: Vec<&str> = vec!["nextest", "run", "--workspace"];
    nextest_args.extend_from_slice(&exclude_args);
    nextest_args.extend_from_slice(passthrough);
    if run_step("cargo nextest run --workspace", "cargo", &nextest_args) != ExitCode::SUCCESS {
        return ExitCode::FAILURE;
    }

    if doc {
        let mut doc_args: Vec<&str> = vec!["test", "--workspace", "--doc"];
        doc_args.extend_from_slice(&exclude_args);
        return run_step("cargo test --workspace --doc", "cargo", &doc_args);
    }
    ExitCode::SUCCESS
}

pub(crate) fn run_step(label: &str, program: &str, args: &[&str]) -> ExitCode {
    println!("==> {label}");
    match Command::new(program).args(args).status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("FAILED: {label} ({status})");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("FAILED: {label} could not start: {err}");
            ExitCode::FAILURE
        }
    }
}
