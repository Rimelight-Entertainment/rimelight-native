mod dev;
mod ffmpeg;
mod gate;
mod pack;

use std::path::PathBuf;
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  dev             run an app in dev: space | media | personal (see `cargo xtask dev`)
  gate quick      cargo fmt --check, clippy -D warnings
  gate test       gate quick, then cargo test --workspace (lib, bins, tests, one thread), then doc tests
  gate targets    cargo check for installed targets: host, wasm32, android (cargo-ndk)
  ffmpeg          fetch the pinned FFmpeg build the apps link against into ffmpeg/current (Windows, once per machine)
  test            cargo nextest run --workspace; args after `--` go to nextest (see `cargo xtask test`)
  pack            build and package an app: space | media | personal (see `cargo xtask pack`)
  gallery-wasm    build the Slint gallery for the web (wasm + JS glue + slint-frame.js) into the web gallery's static folder";

const GALLERY_WASM_USAGE: &str = "\
usage: cargo xtask gallery-wasm [--out <dir>]

  Builds rimelight_gallery for wasm32-unknown-unknown (release), runs wasm-bindgen --target web into <dir>, and writes
  slint-frame.js there: the page script that starts the gallery in a canvas (id slint-gallery) and speaks the rl-gallery
  postMessage protocol (packages/gallery/README.md).
  The default <dir> is ../rimelight/apps/gallery/public/slint, next to this checkout. Also writes index.html, the page the web
  gallery's Parity view frames (it reads the gallery state from the query string, as the web gallery's URLs do).
  Needs the wasm32-unknown-unknown target and wasm-bindgen-cli 0.2.130 (cargo install wasm-bindgen-cli --version 0.2.130).";

/// The page script the bundle needs. It is written next to the generated JS, so the two always match.
const FRAME_JS: &str = r##"// slint-frame.js: starts the Slint gallery (rimelight_gallery.wasm) in the page's canvas and speaks the rl-gallery
// postMessage protocol with the parent page. Written by `cargo xtask gallery-wasm`; see packages/gallery/README.md.
//
// The page needs <canvas id="slint-gallery"> and <script type="module" src="slint/slint-frame.js">.
import init, {
  start,
  get_state,
  set_on_change,
  set_story,
  set_variant,
  set_theme,
  set_locale,
  set_viewport,
  set_text_scale,
  set_reduced_motion,
  set_chrome,
} from "./rimelight_gallery.js";

const CHANNEL = "rl-gallery";
const CANVAS_ID = "slint-gallery";

function reply(event, extra = {}) {
  window.parent.postMessage({ ...extra, type: CHANNEL, event }, "*");
}

function state() {
  return JSON.parse(get_state());
}

// Applies the fields of an inbound message. The story comes before the variant, which belongs to it.
function apply(message) {
  if ("story" in message) set_story(message.story);
  if ("variant" in message) set_variant(message.variant);
  if ("theme" in message) set_theme(message.theme);
  if ("locale" in message) set_locale(message.locale);
  if ("textScale" in message) set_text_scale(message.textScale);
  if ("reducedMotion" in message) set_reduced_motion(message.reducedMotion);
  if ("chrome" in message) set_chrome(message.chrome);
  if ("width" in message && "height" in message) set_viewport(message.width, message.height);
}

const VIEWPORTS = { phone: [390, 844], tablet: [834, 1112] };

function applyQuery(query) {
  const message = {};
  if (query.has("story")) message.story = query.get("story");
  if (query.has("variant")) message.variant = query.get("variant");
  if (query.has("theme")) message.theme = query.get("theme");
  if (query.has("locale")) message.locale = query.get("locale");
  if (query.has("scale")) message.textScale = Number.parseInt(query.get("scale"), 10);
  if (query.has("motion")) message.reducedMotion = query.get("motion") === "reduced";
  if (query.has("chrome")) message.chrome = query.get("chrome") !== "off";
  const size = VIEWPORTS[query.get("viewport")];
  if (size) {
    message.width = size[0];
    message.height = size[1];
  }
  try {
    apply(message);
  } catch (error) {
    reply("error", { message: String(error) });
  }
}

async function boot() {
  try {
    await init();
    start(CANVAS_ID);
    set_on_change((json) => {
      window.parent.postMessage({ ...JSON.parse(json), event: "change" }, "*");
    });
    window.addEventListener("message", (event) => {
      const message = event.data;
      if (!message || message.type !== CHANNEL || event.source !== window.parent) return;
      try {
        apply(message);
      } catch (error) {
        reply("error", { message: String(error) });
      }
    });
    // The page's own query string is the first state (the web gallery's URL keys): ?story=…&variant=…&theme=…&locale=…
    // &viewport=…&scale=…&motion=…&chrome=…. A message from the parent changes it afterwards.
    applyQuery(new URLSearchParams(window.location.search));
    reply("ready", state());
  } catch (error) {
    reply("error", { message: String(error) });
  }
}

boot();
"##;

/// The page the Parity view frames: one full-window canvas and the frame script.
const INDEX_HTML: &str = r##"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Rimelight Slint gallery</title>
    <style>
      html, body { margin: 0; height: 100%; overflow: hidden; }
      canvas { display: block; width: 100%; height: 100%; }
    </style>
  </head>
  <body>
    <canvas id="slint-gallery"></canvas>
    <script type="module" src="./slint-frame.js"></script>
  </body>
</html>
"##;

fn gallery_wasm(args: &[&str]) -> ExitCode {
    let root = crate::ffmpeg::workspace_root();
    let out = match args {
        [] => root.join("../rimelight/apps/gallery/public/slint"),
        ["--out", dir] => PathBuf::from(dir),
        _ => {
            eprintln!("{GALLERY_WASM_USAGE}");
            return ExitCode::from(2);
        }
    };

    let built = run_step(
        "cargo build rimelight_gallery (wasm32, release)",
        "cargo",
        // `cargo rustc --crate-type cdylib` builds the library as a cdylib for wasm-bindgen only; a `cdylib` in Cargo.toml
        // would make every native build link it and collide with the binary's output name.
        &[
            "rustc",
            "-p",
            "rimelight_gallery",
            "--lib",
            "--crate-type",
            "cdylib",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
        ],
    );
    if built != ExitCode::SUCCESS {
        return built;
    }

    if let Err(err) = std::fs::create_dir_all(&out) {
        eprintln!("FAILED: cannot create {}: {err}", out.display());
        return ExitCode::FAILURE;
    }
    let wasm = root
        .join("target")
        .join("wasm32-unknown-unknown")
        .join("release")
        .join("rimelight_gallery.wasm");
    let out_dir = out.to_string_lossy().into_owned();
    let wasm_file = wasm.to_string_lossy().into_owned();
    let bindgen = run_step(
        "wasm-bindgen (--target web)",
        "wasm-bindgen",
        &[
            "--target",
            "web",
            "--out-dir",
            out_dir.as_str(),
            "--out-name",
            "rimelight_gallery",
            wasm_file.as_str(),
        ],
    );
    if bindgen != ExitCode::SUCCESS {
        return bindgen;
    }

    let frame = out.join("slint-frame.js");
    let index = out.join("index.html");
    match std::fs::write(&frame, FRAME_JS).and_then(|()| std::fs::write(&index, INDEX_HTML)) {
        Ok(()) => {
            println!("==> wrote {} and {}", frame.display(), index.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("FAILED: cannot write {}: {err}", frame.display());
            ExitCode::FAILURE
        }
    }
}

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
        ["gate", rest @ ..] => gate::run(rest),
        ["ffmpeg", rest @ ..] => ffmpeg::run(rest),
        ["test", rest @ ..] => run_test(rest),
        ["pack", rest @ ..] => pack::run(rest),
        ["gallery-wasm", rest @ ..] => gallery_wasm(rest),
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
