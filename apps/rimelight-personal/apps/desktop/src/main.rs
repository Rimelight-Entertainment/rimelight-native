//! The Rimelight Personal desktop app: a thin entry. The window, sign-in and every page are in `rimelight_personal_ui_slint`.
//!
//! Run: `cargo run -p personal_desktop`.
//!
//! Flags (all optional):
//! - `--route <path>`: the page shown at start, a concrete path such as `/finances/bills` (default `/`).
//! - `rimelight-personal://<route>` (a copied link, as the Copy link menu writes it): the same as `--route`, for that page.
//! - `--theme <light|dark|system>`: the theme (default system).
//!
//! The instance comes from the environment: `RIMELIGHT_API_BASE`, `RIMELIGHT_ACCESS_AUD`, `RIMELIGHT_ACCESS_TEAM_ORIGIN`.
//!
//! Installed Windows copies (Velopack) check for a newer version before the window opens and update first. The log file is
//! `%LOCALAPPDATA%\rimelight-personal\desktop.log`.

// Release builds are GUI apps: no console window. Debug builds keep the console for `cargo run` logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use rimelight_personal_core::InstanceConfig;
use rimelight_personal_nav::parse;
use rimelight_personal_ui_slint::shell::{BackendStep, BackendUpdate, route_from_link};
use rimelight_ui_kit::theme::Mode;

// The Slint windows (ui/app.slint, compiled by build.rs): the set-up window and, on Windows, the start-up update window.
#[allow(unsafe_code)]
mod windows_ui {
    slint::include_modules!();
}

const TOOL: &str = "personal_desktop";

// Installer hooks, the start-up update check and the forced-update watcher (Windows installed copies only).
#[cfg(windows)]
use update::about_check;
#[cfg(not(windows))]
fn about_check() -> Option<std::sync::Arc<dyn Fn() -> String + Send + Sync>> {
    None
}
mod popout;
mod setup_window;
/// Only the Windows installed copy has an update check.
#[cfg(windows)]
mod update;

fn main() -> ExitCode {
    // First, before anything else: the Velopack install, update and uninstall hooks run here and exit the process.
    #[cfg(windows)]
    {
        update::init();
        set_log_file();
        // Notifications from a `cargo run` copy carry the installed shortcut's app id. A failure is only logged.
        if let Err(e) = rimelight_platform::register_app_user_model_id(
            "velopack.RimelightPersonal",
            "Rimelight Personal",
        ) {
            rimelight_platform::log_line(&format!("app id registration failed: {e}"));
        }
    }

    let raw: Vec<String> = std::env::args().skip(1).collect();
    // A copied link (`rimelight-personal://<route>`, written by the Copy link menu) opens its page, as `--route` does. It is taken
    // out of the arguments first, so it is not read as a flag.
    let mut link_route: Option<String> = None;
    let raw: Vec<String> = raw
        .into_iter()
        .filter(|arg| match route_from_link(arg) {
            Some(path) => {
                link_route = Some(path);
                false
            }
            None => true,
        })
        .collect();
    if raw.first().map(String::as_str) == Some("setup") {
        return run_setup(&raw[1..]);
    }

    let mut route = link_route.unwrap_or_else(|| "/".to_owned());
    let mut mode = Mode::System;
    let mut background = false;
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
            "--route" => route = value.clone(),
            "--theme" => {
                mode = match value.as_str() {
                    "light" => Mode::Light,
                    "dark" => Mode::Dark,
                    "system" => Mode::System,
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
    if parse(&route).is_none() {
        eprintln!("{TOOL}: --route {route:?} is not a known page");
        return ExitCode::from(2);
    }

    // An installed copy checks the feed first and updates before it opens. A copy that is not installed passes straight
    // through. When the check fails and the user quits, the app does not start.
    #[cfg(windows)]
    {
        if !update::gate() {
            return ExitCode::SUCCESS;
        }
        update::watch();
    }

    // The instance this app connects to: the RIMELIGHT_* variables when they are all set (development), otherwise the
    // settings that `personal_desktop setup` saved. Nothing is defaulted.
    let (instance, source) = match instance_from_env_or_settings() {
        Ok(found) => found,
        Err(message) => {
            eprintln!("{TOOL}: {message}");
            return ExitCode::from(2);
        }
    };
    // The backend update is offered only for the saved settings (the RIMELIGHT_* variables are for development).
    let backend = match source {
        InstanceSource::Saved => backend_update(&instance),
        InstanceSource::Environment => None,
    };
    let about = rimelight_personal_ui_slint::shell::About {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        check: about_check(),
    };
    rimelight_personal_ui_slint::shell::set_desktop_window(
        rimelight_personal_ui_slint::shell::DesktopWindow {
            tray: tray_setting(),
            start_hidden: background,
        },
    );
    // The canvas pop-out window's platform hooks (window alpha, z-order, owner, click-through) and its hotkey (Ctrl+Alt+Shift+M).
    // The hotkey is kept until the window closes: dropping the manager unregisters it.
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    canvas_ui::popout_platform::install(Box::new(popout::DesktopPopout));
    #[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
    let _popout_hotkey = popout::start_hotkey();
    match rimelight_personal_ui_slint::shell::run(&route, mode, instance, about, backend) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Where the instance came from: the RIMELIGHT_* variables (development) or the saved settings (a copy that was set up, or
/// has just finished setup).
#[derive(Clone, Copy, PartialEq, Eq)]
enum InstanceSource {
    Environment,
    Saved,
}

/// The three RIMELIGHT_* variables when they are all set; otherwise the settings saved by setup.
fn instance_from_env_or_settings() -> Result<(InstanceConfig, InstanceSource), String> {
    let vars = [
        "RIMELIGHT_API_BASE",
        "RIMELIGHT_ACCESS_AUD",
        "RIMELIGHT_ACCESS_TEAM_ORIGIN",
    ];
    if vars.iter().all(|name| std::env::var_os(name).is_some()) {
        return InstanceConfig::from_env().map(|instance| (instance, InstanceSource::Environment));
    }
    let path = rimelight_personal_core::settings::settings_path()
        .ok_or_else(|| "no settings folder on this computer".to_owned())?;
    match rimelight_personal_core::settings::load(&path)? {
        Some(saved) => saved
            .to_instance()
            .map(|instance| (instance, InstanceSource::Saved)),
        // The set-up window saves the settings it just finished, so this copy counts as saved.
        None => crate::setup_window::run().map(|instance| (instance, InstanceSource::Saved)),
    }
}

/// The backend update for a saved instance: the Worker bundle this app ships with (its build) and the job that updates the
/// backend to it. None when the bundle cannot be read, so the shell offers nothing.
fn backend_update(instance: &InstanceConfig) -> Option<BackendUpdate> {
    let bundle = std::fs::read(setup_window::bundle_path()).ok()?;
    let build = rimelight_personal_core::provision::build_id(&bundle);
    let instance = instance.clone();
    Some(BackendUpdate {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        build,
        run: std::sync::Arc::new(
            move |progress: &dyn Fn(BackendStep), confirm: &dyn Fn(&[String]) -> bool| {
                setup_window::update_backend(&bundle, &instance, progress, confirm)
            },
        ),
    })
}

/// `personal_desktop setup --owner-email <email> --bundle <worker.js>`: signs in to Cloudflare in the browser, sets up
/// the backend in that account (reusing what exists), and saves where this copy connects.
fn run_setup(args: &[String]) -> ExitCode {
    use rimelight_personal_core::cf_oauth;
    use rimelight_personal_core::cloudflare_api::BearerCloudflare;
    use rimelight_personal_core::provision::{Plan, provision};
    use rimelight_personal_core::settings::{self, Settings};

    let mut owner = None;
    let mut bundle = None;
    let mut account = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it.next().cloned();
        match (flag.as_str(), value) {
            ("--owner-email", Some(v)) => owner = Some(v),
            ("--bundle", Some(v)) => bundle = Some(v),
            ("--account", Some(v)) => account = Some(v),
            _ => {
                eprintln!(
                    "{TOOL} setup: usage: setup --owner-email <email> --bundle <worker.js> --account <account-id>"
                );
                return ExitCode::from(2);
            }
        }
    }
    let Some(owner) = owner else {
        eprintln!("{TOOL} setup: needs --owner-email");
        return ExitCode::from(2);
    };
    // The worker bundle ships next to the app (the installer copies it), unless a path is given.
    let bundle = bundle.map(std::path::PathBuf::from).unwrap_or_else(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("worker").join("fetch.js")))
            .unwrap_or_else(|| std::path::PathBuf::from("worker/fetch.js"))
    });
    let bundle = match std::fs::read(&bundle) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("{TOOL} setup: could not read the bundle: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!("Opening the Cloudflare sign-in page...");
    let session = match cf_oauth::sign_in(rimelight_personal_core::signin::open_system_browser) {
        Ok(session) => session,
        Err(e) => {
            eprintln!("{TOOL} setup: {e}");
            return ExitCode::FAILURE;
        }
    };

    let cf = BearerCloudflare::new(session.token);
    // The account: the one given, or the only one this sign-in can see.
    let account = match account {
        Some(id) => id,
        None => match rimelight_personal_core::cloudflare_api::only_account(&cf) {
            Ok(id) => id,
            Err(e) => {
                eprintln!("{TOOL} setup: {e}");
                return ExitCode::FAILURE;
            }
        },
    };

    let plan = Plan {
        account_id: account,
        owner_email: owner,
        bundle,
        // The CLI setup sends no mail settings, so the deployed Worker keeps its own (off on a new account).
        sending_enabled: None,
        mail_domains: None,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let out = match provision(&cf, &plan) {
        Ok(out) => out,
        Err(e) => {
            eprintln!("{TOOL} setup: {e}");
            return ExitCode::FAILURE;
        }
    };

    let Some(path) = settings::settings_path() else {
        eprintln!("{TOOL} setup: no settings folder on this computer");
        return ExitCode::FAILURE;
    };
    let saved = Settings {
        api_base: out.api_base,
        access_aud: out.access_aud,
        access_team_origin: out.team_domain,
    };
    if let Err(e) = settings::save(&path, &saved) {
        eprintln!("{TOOL} setup: {e}");
        return ExitCode::FAILURE;
    }
    println!("Set up. This copy now connects to {}", saved.api_base);
    ExitCode::SUCCESS
}

/// "Keep running in the tray" when the window closes: on unless `%LOCALAPPDATA%\Rimelight Personal\tray.txt` says `off`.
#[cfg(windows)]
fn tray_setting() -> bool {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return true;
    };
    let path = std::path::PathBuf::from(local)
        .join("Rimelight Personal")
        .join("tray.txt");
    std::fs::read_to_string(path).map_or(true, |text| text.trim() != "off")
}

/// Off Windows there is no tray: the window closes and the app quits, as before.
#[cfg(not(windows))]
fn tray_setting() -> bool {
    false
}

/// Sends the log lines (`rimelight_platform::log_line`) to `%LOCALAPPDATA%\rimelight-personal\desktop.log`. Without the folder, the
/// lines are dropped.
#[cfg(windows)]
fn set_log_file() {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let folder = std::path::PathBuf::from(local).join("Rimelight Personal");
    if std::fs::create_dir_all(&folder).is_ok() {
        rimelight_platform::set_log_file(folder.join("desktop.log"));
    }
}
