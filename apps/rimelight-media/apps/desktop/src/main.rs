//! Rimelight Media: one small Windows app for pictures, video, music, screenshots, screen recording and voice recording.
//!
//! Usage:
//! - `rimelight-media [files...]`: open the files (how Windows starts it for a default app, one start per file).
//! - `--background`: start in the tray with the global keys and no window (start-with-Windows entry).
//! - `--snip region|window|screen`: start a snip at once.
//! - `--write-icon <file.ico>`: write the app icon and exit (used by `cargo xtask media pack`).
//! - `--screenshot <file.png>`: open the window without focus, behind other windows, draw about 120 frames, save the
//!   window's picture and exit (used by automated checks).
//! - `--selftest <dir>`: smoke-test the desktop-only capture and OCR paths against files in `dir`; exits 0/1.

// Release builds are GUI apps: no console window (as rimelight-space's desktop app).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod archive;
mod cameractl;
mod capture;
mod capturectl;
mod cast;
mod fileops;
mod files;
mod filesctl;
mod highlight;
mod hotkeys;
mod install;
mod keymap;
mod instance;
mod mediactl;
mod picture;
mod prefs;
mod settingsctl;
mod setupctl;
mod textctl;
mod ui;
mod viewer;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rimelight_update::{Config, Feed, Updater};
use slint::ComponentHandle as _;

const TOOL: &str = "rimelight-media";

/// "owner/name" of the GitHub repository whose releases feed updates. The release workflow sets it from
/// GITHUB_REPOSITORY when it builds; a local build without it doesn't check for updates.
const REPO: Option<&str> = option_env!("RIMELIGHT_MEDIA_REPO");

/// The window class of every window of ours (set through winit's attributes), so the no-animation hook can tell them
/// from anyone else's.
const WINDOW_CLASS: &str = "RimelightMediaWindow";

/// True on the run the installer starts right after installing.
static FIRST_RUN: AtomicBool = AtomicBool::new(false);

/// The Media update feed: its own folder in the rimelight.com bucket (release-media.yml), not the shared GitHub releases.
const MEDIA_FEED_URL: &str = "https://rimelight.com/v1/apps/media/releases/win";

/// This copy's updater, or None when updates are off: a copy that isn't installed. The feed is
/// RIMELIGHT_MEDIA_UPDATE_URL (a folder or web address, for testing a release locally) or else the repository's releases.
fn updater() -> Option<Arc<Updater>> {
    static UPDATER: OnceLock<Option<Arc<Updater>>> = OnceLock::new();
    UPDATER
        .get_or_init(|| {
            let feed = match std::env::var("RIMELIGHT_MEDIA_UPDATE_URL") {
                Ok(location) => Feed::Location { location },
                Err(_) => Feed::Http {
                    url: MEDIA_FEED_URL.to_string(),
                },
            };
            Updater::new(Config { feed }).map(Arc::new)
        })
        .clone()
}

/// The releases web page of this build's repository, for the release notes link.
fn releases_page() -> Option<String> {
    Feed::GithubReleases {
        repo: REPO?.to_string(),
    }
    .releases_page()
}

struct Args {
    /// Every file named on the command line (Explorer starts one copy per file opened).
    files: Vec<PathBuf>,
    screenshot: Option<PathBuf>,
    selftest: Option<PathBuf>,
    background: bool,
    snip: Option<String>,
    write_icon: Option<PathBuf>,
    /// Started by another copy that is handing over (tray <-> window, see app::handoff): wait for it to exit.
    takeover: bool,
    /// The process id of the copy being replaced (with --takeover): this copy waits for it to end first.
    after: Option<u32>,
    /// The tab to open on (with --takeover).
    page: Option<String>,
}

fn parse() -> Result<Args, String> {
    let mut args = Args {
        files: Vec::new(),
        screenshot: None,
        selftest: None,
        background: false,
        snip: None,
        write_icon: None,
        takeover: false,
        after: None,
        page: None,
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--screenshot") => {
                args.screenshot = Some(it.next().ok_or("--screenshot needs a file")?.into())
            }
            Some("--selftest") => {
                args.selftest = Some(it.next().ok_or("--selftest needs a directory")?.into())
            }
            Some("--background") => args.background = true,
            Some("--takeover") => args.takeover = true,
            Some("--after") => {
                args.after = it
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .and_then(|s| s.parse().ok())
            }
            Some("--page") => args.page = it.next().and_then(|s| s.into_string().ok()),
            Some("--write-icon") => {
                args.write_icon = Some(it.next().ok_or("--write-icon needs a file")?.into())
            }
            Some("--snip") => {
                args.snip = Some(
                    it.next()
                        .and_then(|s| s.into_string().ok())
                        .ok_or("--snip needs region, window or screen")?,
                )
            }
            // Win+Shift+S (and Print Screen without the Snipping Tool) start the ms-screenclip: link.
            Some(uri) if uri.to_ascii_lowercase().starts_with("ms-screenclip:") => {
                args.snip = Some(instance::screenclip_mode(uri))
            }
            Some(flag) if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            _ => args.files.push(PathBuf::from(a)),
        }
    }
    Ok(args)
}

/// Smoke-tests the desktop-only capture and OCR paths. The codec/format checks live in
/// `cargo test -p rimelight_media` and `cargo test -p rimelight_picture` instead.
///
/// Run with: `rimelight-media --selftest <path/to/packages/media/samples>`
fn selftest(dir: &std::path::Path) -> ExitCode {
    let mut ok = true;
    // Text extractor: write text into a white picture, read it back with Windows' text recognition.
    let blank = rimelight_picture::Picture {
        w: 640,
        h: 120,
        rgba: vec![255; 640 * 120 * 4],
    };
    let mark = rimelight_picture::Mark {
        kind: 4,
        rgba: [0, 0, 0, 255],
        width: 10.0,
        points: vec![(20.0, 30.0)],
        text: "Rimelight Media 2026".into(),
        filled: false,
        image: None,
        angle: 0.0,
    };
    match rimelight_picture::burn_marks(&blank, &[mark], false)
        .and_then(|p| rimelight_platform::recognise_text(&p.rgba, p.w, p.h))
    {
        Ok(text) if text.contains("Rimelight") => println!("text extractor: ok, read {text:?}"),
        Ok(text) => {
            ok = false;
            println!("text extractor: read {text:?}, expected the sample text")
        }
        Err(e) => {
            ok = false;
            println!("text extractor: failed: {e}")
        }
    }
    match capture::grab::screenshot() {
        Ok((pic, rect)) => println!(
            "screenshot: ok, {}x{} at {},{}",
            pic.w, pic.h, rect.x, rect.y
        ),
        Err(e) => {
            ok = false;
            println!("screenshot: failed: {e}")
        }
    }
    let path = dir.join("selftest-recording.mp4");
    let _ = std::fs::remove_file(&path);
    let rect = rimelight_platform::ScreenRect {
        x: 0,
        y: 0,
        w: 640,
        h: 360,
    };
    match capture::recorder::start(capture::recorder::Options {
        screen: Some((rect, 30)),
        camera: None,
        system_audio: true,
        mic: false,
        path,
        mic_name: None,
    }) {
        Ok(rec) => {
            println!("recording: started {:?}", rec.notes);
            std::thread::sleep(Duration::from_secs(2));
            match rec
                .finish()
                .and_then(|p| rimelight_media::engine::player::probe(&p).map(|i| (p, i)))
            {
                Ok((p, i)) => println!(
                    "recording: ok, {} ms, video {:?}, {} audio tracks, {}",
                    i.duration_ms,
                    i.video,
                    i.audio.len(),
                    p.display()
                ),
                Err(e) => {
                    ok = false;
                    println!("recording: failed: {e}")
                }
            }
        }
        Err(e) => {
            ok = false;
            println!("recording: failed to start: {e}")
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn main() -> ExitCode {
    // First: during install, update and uninstall Velopack runs its hooks here and exits.
    rimelight_update::init(|app| {
        app.on_after_install_fast_callback(|_| install::after_install())
            .on_after_update_fast_callback(|_| install::after_update())
            // The installer starts the app once when it finishes: that run shows the setup window instead of the app.
            .on_first_run(|_| FIRST_RUN.store(true, std::sync::atomic::Ordering::Relaxed))
            .on_before_uninstall_fast_callback(|_| install::unregister_all())
    });
    // The hook log (rimelight_platform::log_line) goes to the data folder from here on.
    rimelight_platform::set_log_file(prefs::data_dir().join("hook-log.txt"));
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            return ExitCode::from(2);
        }
    };
    if let Some(path) = &args.write_icon {
        return if install::write_icon(path) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    if let Some(dir) = &args.selftest {
        return selftest(dir);
    }

    let checking = args.screenshot.is_some();

    // The files this copy opens itself: all of them, minus those a running copy takes over (below).
    let mut to_open = args.files.clone();

    // One running copy: hand this start's requests to it and leave. Each file is its own request, so all of them arrive.
    if !checking {
        // Without files, the one request of this start (a snip, the tray, or the window).
        let request = if !args.files.is_empty() {
            None
        } else if let Some(m) = &args.snip {
            Some(instance::Request::Snip(m.clone()))
        } else if args.background {
            Some(instance::Request::Nothing)
        } else {
            Some(instance::Request::Show)
        };
        // A hand-over names the copy it replaces: that copy has to end before this one takes the start lock.
        if let Some(pid) = args.after {
            rimelight_platform::wait_for_exit(pid, 15_000);
        }
        // Explorer starts one copy per file when several are opened together, all at once. Only the copy holding the
        // start lock goes on; the others wait for it to start listening and hand it their file. A copy that still can't
        // get the lock after 10 s says so in the hook log, and keeps trying for 30 s more before it gives up.
        let mut waited = 0;
        loop {
            if !args.takeover {
                // Files a running copy has taken are dropped from to_open; the rest are sent again next time round.
                to_open.retain(|f| {
                    !instance::forward(&instance::Request::Open(f.display().to_string()))
                });
                let delivered = match &request {
                    Some(r) => instance::forward(r),
                    None => to_open.is_empty(),
                };
                if delivered {
                    return ExitCode::SUCCESS;
                }
            }
            if rimelight_platform::take_start_lock("Local\\RimelightMedia.Instance") {
                break;
            }
            if waited == 100 {
                rimelight_platform::log_line(
                    "the start lock is still held after 10 s: waiting longer",
                );
            }
            if waited >= 400 {
                rimelight_platform::log_line(
                    "gave up waiting for the start lock after 40 s: this start did nothing",
                );
                // The logger thread writes the line in the background: give it a moment before the exit.
                std::thread::sleep(Duration::from_millis(300));
                return ExitCode::FAILURE;
            }
            waited += 1;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let mut selector = slint::BackendSelector::new().backend_name("winit".into());
    // In the tray (no window) the software renderer: about 40 MB less than the GPU one, which Windows sets up even for a
    // window that is never shown. Snips draw fine with it. Showing the window hands over to a fresh GPU copy (app::handoff).
    if args.background && !checking {
        selector = selector.renderer_name("software".into());
    }
    selector = selector.with_winit_window_attributes_hook(move |attrs| {
        // Our own window class: the creation hook (rimelight_platform::start_no_window_animations) turns animations off for it.
        #[cfg(windows)]
        let attrs = {
            use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows as _;
            attrs.with_class_name(WINDOW_CLASS)
        };
        if !checking {
            return attrs;
        }
        // A check never takes focus and stays behind the person's windows (a covered window still draws on Windows).
        let attrs = attrs.with_active(false);
        #[cfg(windows)]
        let attrs =
            attrs.with_window_level(slint::winit_030::winit::window::WindowLevel::AlwaysOnBottom);
        attrs
    });
    if let Err(e) = selector.select() {
        eprintln!("{TOOL}: no window system: {e}");
        return ExitCode::FAILURE;
    }
    // No window of ours zooms or fades in: animations are turned off as each one is created (on this, the UI thread).
    rimelight_platform::start_no_window_animations(WINDOW_CLASS);

    let app = match app::build(args.background && !checking) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            return ExitCode::FAILURE;
        }
    };

    if !checking {
        app::start_hotkeys(&app);
        instance::serve(app::handle_request);
        let keep = app.prefs.borrow().background;
        capturectl::ensure_tray(&app, keep);
    }

    if let Some(page) = &args.page {
        app::go(&app, page);
    }
    // Files are queued after the page, so they open over it (and a handed-over set replaces the page's own file).
    for file in to_open {
        app::queue_open(&app, file);
    }
    // The installer's first run: the setup window instead of the app.
    let first_run =
        !checking && FIRST_RUN.load(std::sync::atomic::Ordering::Relaxed) && setupctl::show(&app);
    if !(args.background && !checking) && !first_run {
        // Centred before the window shows, as Rimelight Personal does, so it never appears at the system's default spot.
        if !checking {
            rimelight_platform::center_window(&app.ui);
        }
        if let Err(e) = app.ui.show() {
            eprintln!("{TOOL}: {e}");
            return ExitCode::FAILURE;
        }
    }
    if let Some(mode) = &args.snip {
        capturectl::snip(&app, mode);
    }
    if !checking {
        app::check_updates(&app, false);
    }

    // The check: about 120 frames (~2 s), then the window's picture.
    let _check_timer = args.screenshot.map(|out| {
        let timer = slint::Timer::default();
        let frames = std::cell::Cell::new(0u32);
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                app::with_app(|a| {
                    a.ui.window().request_redraw();
                    frames.set(frames.get() + 1);
                    if frames.get() < 120 {
                        return;
                    }
                    let code = match a.ui.window().take_snapshot() {
                        Ok(buf) => match image::RgbaImage::from_raw(
                            buf.width(),
                            buf.height(),
                            buf.as_bytes().to_vec(),
                        ) {
                            Some(img) => {
                                if let Some(dir) = out.parent() {
                                    let _ = std::fs::create_dir_all(dir);
                                }
                                match img.save_with_format(&out, image::ImageFormat::Png) {
                                    Ok(()) => 0,
                                    Err(e) => {
                                        eprintln!("{TOOL}: could not save {}: {e}", out.display());
                                        1
                                    }
                                }
                            }
                            None => 1,
                        },
                        Err(e) => {
                            eprintln!("{TOOL}: could not take the window's picture: {e}");
                            1
                        }
                    };
                    if code != 0 {
                        std::process::exit(code);
                    }
                    let _ = slint::quit_event_loop();
                });
            },
        );
        timer
    });

    let result = slint::run_event_loop_until_quit();
    drop(_check_timer);
    app::shutdown();
    if !checking {
        instance::release();
    }
    drop(app);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            ExitCode::FAILURE
        }
    }
}
