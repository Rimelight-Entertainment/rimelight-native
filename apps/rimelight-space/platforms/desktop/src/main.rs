//! The desktop app: opens the Slint app shell in one window titled "Rimelight Space".
//!
//! Run: `cargo run -p rimelight_desktop`. The window and its wiring live in `space_ui` (`slint_ui::app_shell`).
//!
//! The open workspaces are loaded from `<app data>/rimelight-space/workspaces.txt` at start and saved there about a second
//! after each change, and on close (planned feature B3). Without an app-data folder they are kept in memory only.
//!
//! Flags (all optional):
//! - `--route <path>`: a page to open as a new tab (a concrete path such as `/calendar`). Without it the saved workspaces
//!   open as they were, or one Home workspace when nothing is saved.
//! - `--theme <light|dark|system>`: the theme (default system).
//!
//! Installed Windows copies (Velopack, decision 0047) check for a newer version before the window opens and update first.

// Release builds are GUI apps: no console window. Debug builds keep the console for `cargo run` logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::rc::Rc;
use std::sync::Arc;

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
mod popout;

// Installer hooks, the start-up update check and the forced-update watcher (REL.2 and REL.3, decision 0047).
#[cfg(windows)]
mod update;
#[cfg(windows)]
use update::about_check;
/// Only the Windows installed copy has an update check.
#[cfg(not(windows))]
fn about_check() -> Option<std::sync::Arc<dyn Fn() -> String + Send + Sync>> {
    None
}

use slint::ComponentHandle as _;
use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use space_client::api::ApiClient;
use space_client::session_store::{KeyringStore, MemorySessionStore, SessionStore, StoredSession};
use space_nav::parse;
use space_ui::slint_ui::app_shell;
use space_ui::slint_ui::drive_page;
use space_ui::slint_ui::session_driver;
use space_ui::slint_ui::workspace::{APP_FOLDER, FileStore, MemoryStore, Store};
use space_ui::slint_ui::{SessionPhase, Shell, WindowCtl};
use space_ui::theme::ThemeMode;

const TOOL: &str = "space_desktop";

/// Where the session is kept: the system's credential store, or only in memory when `RIMELIGHT_SESSION` gives one. The website's
/// local copy makes such a session, and using it leaves the real sign-in alone.
fn session_store() -> Arc<dyn SessionStore> {
    let Ok(session_token) = std::env::var("RIMELIGHT_SESSION") else {
        return Arc::new(KeyringStore);
    };
    let store = MemorySessionStore::new();
    // The start-up check fills in who it belongs to.
    let _ = store.save(&StoredSession {
        session_token,
        ..StoredSession::default()
    });
    Arc::new(store)
}

/// The Rimelight Space API. `RIMELIGHT_API_URL` overrides it (for a local or staging backend).
const DEFAULT_API_URL: &str = "https://rimelight.com";

/// "Keep running in the tray" when the window closes: on unless `%LOCALAPPDATA%\Rimelight Space\tray.txt` says `off`.
fn tray_setting() -> bool {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return true;
    };
    let path = std::path::PathBuf::from(local)
        .join("Rimelight Space")
        .join("tray.txt");
    std::fs::read_to_string(path).map_or(true, |text| text.trim() != "off")
}

fn main() -> ExitCode {
    // First, before anything else: the Velopack install, update and uninstall hooks run here and exit the process.
    #[cfg(windows)]
    update::init();
    let mut route: Option<String> = None;
    let mut mode = ThemeMode::System;
    let mut background = false;
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut args = raw.iter();
    while let Some(flag) = args.next() {
        if flag == "--background" {
            background = true;
            continue;
        }
        let Some(value) = args.next() else {
            eprintln!("{TOOL}: {flag} needs a value");
            return ExitCode::from(2);
        };
        match flag.as_str() {
            "--route" => route = Some(value.clone()),
            "--theme" => {
                mode = match value.as_str() {
                    "light" => ThemeMode::Light,
                    "dark" => ThemeMode::Dark,
                    "system" => ThemeMode::System,
                    other => {
                        eprintln!("{TOOL}: --theme must be light, dark or system, got {other:?}");
                        return ExitCode::from(2);
                    }
                }
            }
            other => {
                eprintln!("{TOOL}: unknown argument {other:?}");
                return ExitCode::from(2);
            }
        }
    }
    if let Some(route) = &route
        && parse(route).is_none()
    {
        eprintln!("{TOOL}: --route {route:?} is not a known page");
        return ExitCode::from(2);
    }
    // An installed copy checks the feed first and updates before it opens (decision 0047). A copy that is not installed,
    // such as `cargo run`, passes straight through. When the check fails and the user quits, the app does not start.
    #[cfg(windows)]
    {
        if !update::gate() {
            return ExitCode::SUCCESS;
        }
        update::watch();
    }
    // Windows shows the app's toasts only for a registered app id. Installed copies have it from the shortcut, and a
    // `cargo run` copy registers it here, once per start. A failure is logged and never stops the app.
    #[cfg(windows)]
    if let Err(reason) = rimelight_platform::register_app_user_model_id(
        // The same id as `space_area_home::mail::NOTIFICATION_APP_ID` (this crate does not depend on the home area).
        "velopack.RimelightSpace",
        "Rimelight Space",
    ) {
        eprintln!("{TOOL}: notifications may not show: {reason}");
    }
    let store: Rc<dyn Store> = match FileStore::in_app_data(APP_FOLDER) {
        Some(store) => Rc::new(store),
        None => {
            eprintln!("{TOOL}: no app data folder, the workspaces are not saved");
            Rc::new(MemoryStore::default())
        }
    };
    app_shell::set_tray_setting(tray_setting());
    let app = match app_shell::build_with_store(
        route.as_deref(),
        mode,
        Rc::new(app_shell::NoLocation),
        store,
    ) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The window draws its own frame: the title bar moves, minimises, maximises and closes it.
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    rimelight_platform::wire_frame!(app.ui, WindowCtl);
    // The window opens on the loading phase; the session driver checks the stored session and sets the next phase.
    // One running copy: a later start shows this window and exits. Hidden in the tray, the window is still the one copy.
    #[cfg(windows)]
    let _instance = {
        let weak = app.ui.as_weak();
        match rimelight_platform::acquire_single_instance(
            "RimelightSpace",
            !background,
            move || {
                let weak = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        let _ = ui.show();
                        rimelight_platform::focus_window(ui.window());
                    }
                });
            },
        ) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => return ExitCode::SUCCESS,
            Err(reason) => {
                eprintln!("{TOOL}: single instance: {reason}");
                None
            }
        }
    };
    app.ui.set_session_phase(SessionPhase::Loading);
    // The About dialog: its credit links open in the browser, and an installed copy checks for updates on a worker thread
    // (the check blocks on the network).
    app.ui.global::<Shell>().on_open_link(|url| {
        let _ = rimelight_platform::open_uri(url.as_str());
    });
    app.ui
        .global::<Shell>()
        .on_quit_clicked(|| std::process::exit(0));
    // The Give Feedback and Report Issue forms: each submit opens a GitHub issue in the browser and reports whether it opened.
    let weak = app.ui.as_weak();
    app.ui
        .global::<Shell>()
        .on_feedback_submitted(move |kind, message| {
            let Some(ui) = weak.upgrade() else { return };
            let title = rimelight_platform::issue_title(&format!("Feedback ({kind}): {message}"));
            let opened = rimelight_platform::open_uri(&rimelight_platform::new_issue_url(
                &title, &message, "feedback",
            ));
            ui.global::<Shell>()
                .set_feedback_status(if opened { 1 } else { 2 });
            ui.global::<Shell>().set_feedback_detail(
                if opened {
                    ""
                } else {
                    "Check your default browser."
                }
                .into(),
            );
        });
    let weak = app.ui.as_weak();
    app.ui
        .global::<Shell>()
        .on_report_submitted(move |title, description| {
            let Some(ui) = weak.upgrade() else { return };
            let url = rimelight_platform::new_issue_url(
                &rimelight_platform::issue_title(&title),
                &description,
                "bug",
            );
            let opened = rimelight_platform::open_uri(&url);
            ui.global::<Shell>()
                .set_report_status(if opened { 1 } else { 2 });
            ui.global::<Shell>().set_report_detail(
                if opened {
                    ""
                } else {
                    "Check your default browser."
                }
                .into(),
            );
        });
    let about_check = about_check();
    app.ui
        .global::<Shell>()
        .set_about_can_check(about_check.is_some());
    if let Some(check) = about_check {
        let weak = app.ui.as_weak();
        app.ui.global::<Shell>().on_about_check_requested(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.global::<Shell>().set_about_checking(true);
            ui.global::<Shell>()
                .set_about_status("Checking for updates...".into());
            let check = check.clone();
            let weak = weak.clone();
            std::thread::spawn(move || {
                let answer = check();
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.global::<Shell>().set_about_checking(false);
                    ui.global::<Shell>().set_about_status(answer.into());
                });
            });
        });
    }
    // Files dragged over or dropped on the window go to the focused page: the Assets page uploads them into its open folder,
    // an open canvas adds them to the canvas (CV.7). Any other page ignores them (no hover either). Winit sends one
    // DroppedFile per file; each is passed on its own, and the page gathers them into one batch.
    app.ui.window().on_winit_window_event(|_window, event| {
        let route = app_shell::focused_route();
        let on_assets = drive_page::scope_of(&route).is_some();
        let on_canvas = canvas_ui::page::canvas_id_of(&route).is_some();
        match event {
            winit::event::WindowEvent::HoveredFile(_) => {
                if on_assets {
                    drive_page::drop_hover(true);
                } else if on_canvas {
                    canvas_ui::page::drop_hover(true);
                }
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                drive_page::drop_hover(false);
                canvas_ui::page::drop_hover(false);
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                if on_assets {
                    drive_page::files_dropped(path.clone());
                } else if on_canvas {
                    canvas_ui::page::files_dropped(vec![path.clone()], None);
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
    // The canvas pop-out window's platform hooks (CV.12): window alpha, z-order, owner, click-through and the hotkey.
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    canvas_ui::popout_platform::install(Box::new(popout::DesktopPopout));
    // Kept until the loop ends: dropping the manager unregisters the hotkey and dropping the timer stops its poll.
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    let _popout_hotkey = popout::start_hotkey();
    let base = std::env::var("RIMELIGHT_API_URL").unwrap_or_else(|_| DEFAULT_API_URL.to_string());
    let api = Arc::new(ApiClient::new(base, "/v1"));
    let sessions = session_store();
    // Kept until the loop ends: dropping it stops the periodic server check.
    let _session = session_driver::attach(&app, api, sessions);
    rimelight_platform::center_window(&app.ui);
    match app_shell::run_built(&app, !background) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            ExitCode::FAILURE
        }
    }
}
