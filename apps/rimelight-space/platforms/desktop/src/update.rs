//! Self-update for installed copies (REL.2 and REL.3, decision 0047). The updater, the feed, the minimum-version check and the
//! start-up window's logic are the shared crate `rimelight_update` (rimelight-rs). This module keeps what is Space's own: the
//! feed, the channel, the start-up window (`rimelight_update_slint::UpdateWindow`) and the three entry points `main` calls.
//!
//! An installed copy is one that `Setup.exe` (Velopack) put under `%LOCALAPPDATA%`. `gate` runs before the app shell opens:
//! it checks the feed, and when a newer version exists it downloads it, applies it and restarts into it, so nobody
//! uses an old version after a launch. The owner chose that the check must succeed before the app opens: when it fails, the
//! window shows the error with Try again and Quit, and the app does not start. A copy run from `cargo run` is not
//! installed, so the updater is `None` and the gate lets it through.
//!
//! The feed is the website Worker route `/v1/releases/win/` (files in R2 under `space/releases/win/`). Next to Velopack's
//! own files it carries `min-version.win.txt`: one version line. `watch` re-checks it while the app runs, and an
//! installed copy below it updates and restarts at once (a backend change that old clients cannot work with).

use std::sync::Arc;

use rimelight_update::{DEFAULT_WATCH_INTERVAL, Updater};

/// The update feed. `RIMELIGHT_UPDATE_URL` overrides it (a local folder served over HTTP, or staging).
const DEFAULT_FEED_URL: &str = "https://rimelight.com/v1/releases/win";

// The start-up window: defines `start_up_gate(Option<Arc<Updater>>) -> bool` in this module. The icon is compiled into the
// binary, so an installed copy has it.
rimelight_update::update_window_gate!(
    rimelight_update_slint::UpdateWindow,
    rimelight_update_slint::WindowCtl,
    "Rimelight Space",
    slint::Image::load_from_svg_data(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/logo/logo_color.svg"
    )))
    .unwrap_or_default(),
);

/// Runs the Velopack install, update and uninstall hooks. Must be the first call in `main`: for a hook run it does its
/// work and exits the process. Velopack makes the shortcuts (see the pack command), so there is no hook work of our own.
pub fn init() {
    rimelight_update::init(|app| app);
}

/// The updater for this copy, or `None` when this run is not installed (a `cargo run` build).
fn updater() -> Option<Arc<Updater>> {
    Updater::from_http_env("RIMELIGHT_UPDATE_URL", DEFAULT_FEED_URL)
}

/// Runs before the app shell opens. Returns `true` when the app should start: this copy is not installed, or it is up to
/// date. Returns `false` when the user quit the update window after a failed check.
pub fn gate() -> bool {
    start_up_gate(updater())
}

/// The About dialog's update check for an installed copy: checks now, and installs a downloaded update when the app closes.
/// `None` for a copy run from the build, which has nothing to update.
pub fn about_check() -> Option<Arc<dyn Fn() -> String + Send + Sync>> {
    updater()?;
    Some(Arc::new(|| {
        let Some(updater) = updater() else {
            return "Updates are checked in the installed app.".to_owned();
        };
        match updater.check_and_download(&|_| {}) {
            rimelight_update::Outcome::UpToDate => "You have the latest version.".to_owned(),
            rimelight_update::Outcome::Ready(info) => {
                updater.apply_on_exit(&info);
                "An update is downloaded. It installs when you close the app.".to_owned()
            }
            rimelight_update::Outcome::Failed(message) => message,
        }
    }))
}

/// While the app runs: every half hour, when this copy is below the feed's minimum version, update and restart at once.
/// An update that is not required waits for the next start, where `gate` applies it.
pub fn watch() {
    if let Some(updater) = updater() {
        updater.watch(DEFAULT_WATCH_INTERVAL);
    }
}
