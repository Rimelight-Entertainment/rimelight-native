//! The Rimelight Companion desktop app: a thin entry. The window is in `companion_ui`.
//!
//! Run: `cargo run -p companion_desktop`.
//!
//! Flags (all optional):
//! - `--route <path>`: the page shown at start, such as `/db/items`.
//! - `rimelight-companion://<route>` (a copied link): the same, for that page.
//! - `--theme <light|dark|system>`: the theme of this run.
//! - `--background`: start in the tray, with no window.
//!
//! Closing the window keeps the app in the tray, unless `%LOCALAPPDATA%\Rimelight Companion\tray.txt` says `off`.
//!
//! `RIMELIGHT_COMPANION_SERVER` names another server than rimelight.com, for development. Its content is kept apart.
//!
//! An installed Windows copy looks for new versions while it runs (`update`).
//!
//! The log file is `%LOCALAPPDATA%\Rimelight Companion\desktop.log`.

// Release builds are GUI apps: no console window. Debug builds keep the console for `cargo run` logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;

use companion_ui::shell::{Start, is_route, route_from_link, run};
use rimelight_ui_kit::theme::Mode;

#[cfg(windows)]
mod update;

fn main() -> ExitCode {
    #[cfg(windows)]
    update::init();
    set_log_file();
    // Windows shows the app's notices only for an id it knows.
    #[cfg(windows)]
    if let Err(reason) = rimelight_platform::register_app_user_model_id(
        companion_ui::online::APP_ID,
        "Rimelight Companion",
    ) {
        rimelight_platform::log_line(&format!("notices may not show: {reason}"));
    }
    let started = read_arguments(std::env::args().skip(1)).and_then(open);
    match started {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("companion_desktop: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs the window until it closes, then installs a downloaded version.
fn open(start: Start) -> Result<(), String> {
    #[cfg(windows)]
    let updates = update::installed();
    #[cfg(windows)]
    let start = Start {
        updates: updates
            .clone()
            .map(|updates| updates as std::sync::Arc<dyn companion_ui::updates::Updates>),
        ..start
    };
    run(start).map_err(|error| error.to_string())?;
    #[cfg(windows)]
    if let Some(updates) = updates {
        updates.finish();
    }
    Ok(())
}

fn read_arguments(mut arguments: impl Iterator<Item = String>) -> Result<Start, String> {
    let mut start = Start {
        route: None,
        theme: None,
        version: env!("CARGO_PKG_VERSION"),
        updates: None,
        tray: tray_setting(),
        background: false,
    };
    while let Some(argument) = arguments.next() {
        if argument == "--background" {
            start.background = true;
            continue;
        }
        if let Some(route) = route_from_link(&argument) {
            // A link to a page this version doesn't have opens the app as it was.
            start.route = Some(route).filter(|route| is_route(route));
            continue;
        }
        let value = arguments.next().unwrap_or_default();
        match (argument.as_str(), value.as_str()) {
            ("--route", route) if is_route(route) => start.route = Some(value),
            ("--route", _) => return Err(format!("{value:?} is not a page")),
            ("--theme", "light") => start.theme = Some(Mode::Light),
            ("--theme", "dark") => start.theme = Some(Mode::Dark),
            ("--theme", "system") => start.theme = Some(Mode::System),
            ("--theme", _) => return Err("--theme is light, dark or system".to_owned()),
            _ => return Err(format!("unknown argument {argument:?}")),
        }
    }
    Ok(start)
}

/// "Keep running in the tray" when the window closes: on unless `tray.txt` says `off`. Only Windows has the tray.
fn tray_setting() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return true;
    };
    let path = std::path::PathBuf::from(local)
        .join("Rimelight Companion")
        .join("tray.txt");
    std::fs::read_to_string(path).map_or(true, |text| text.trim() != "off")
}

fn set_log_file() {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let folder = std::path::PathBuf::from(local).join("Rimelight Companion");
        if std::fs::create_dir_all(&folder).is_ok() {
            rimelight_platform::set_log_file(folder.join("desktop.log"));
        }
    }
}
