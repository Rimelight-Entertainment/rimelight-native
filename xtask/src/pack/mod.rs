mod media;
mod personal;
mod space;

use std::process::ExitCode;

pub fn run(args: &[&str]) -> ExitCode {
    match args {
        ["space", "version"] => space::run(&["version"]),
        ["space", rest @ ..] => {
            let mut forwarded = Vec::with_capacity(rest.len() + 1);
            forwarded.push("pack");
            forwarded.extend_from_slice(rest);
            space::run(&forwarded)
        }
        ["media", "vpk-version"] => media::run(&["vpk-version"]),
        ["media", rest @ ..] => {
            let mut forwarded = Vec::with_capacity(rest.len() + 1);
            forwarded.push("pack");
            forwarded.extend_from_slice(rest);
            media::run(&forwarded)
        }
        ["personal", "--version", version] => personal::run(version),
        _ => {
            eprintln!(
                "usage: cargo xtask pack <space|media|personal> [options]\n\
                 \n\
                 apps:\n\
                 \x20 space [version | --expect-version <x.y.z> --out <dir> --no-download]\n\
                 \x20 media [vpk-version | --version <x.y.z> --repo <owner/name> --install]\n\
                 \x20 personal --version <x.y.z>"
            );
            ExitCode::from(2)
        }
    }
}
