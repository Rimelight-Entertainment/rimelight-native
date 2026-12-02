mod dev;
mod ffmpeg;
mod gate;
mod pack;

use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  dev             run an app in dev: space | media | personal (see `cargo xtask dev`)
  gate quick      cargo fmt --check, clippy -D warnings
  gate test       gate quick, then cargo test --workspace (lib, bins, tests, one thread), then doc tests
  gate targets    cargo check for installed targets: host, wasm32, android (cargo-ndk)
  ffmpeg          fetch the pinned FFmpeg build the apps link against into ffmpeg/current (Windows, once per machine)
  pack            build and package an app: space | media | personal (see `cargo xtask pack`)";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["dev", rest @ ..] => dev::run(rest),
        ["gate", rest @ ..] => gate::run(rest),
        ["ffmpeg", rest @ ..] => ffmpeg::run(rest),
        ["pack", rest @ ..] => pack::run(rest),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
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
