//! Updates of installed Windows copies, with the shared updater (`rimelight_update`). The window shows them (`companion_ui::updates`);
//! this module names the feed and installs what was downloaded, once the window has closed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use companion_ui::updates::Updates;
use rimelight_update::{Outcome, UpdateInfo, Updater};

/// The Companion's own folder in the bucket, which release-companion.yml fills. `RIMELIGHT_COMPANION_UPDATE_URL` names another, to try a release.
const FEED_URL: &str = "https://rimelight.com/v1/apps/companion/releases/win";
const FEED_ENV: &str = "RIMELIGHT_COMPANION_UPDATE_URL";

/// Runs the installer's own steps. It must be the first call in `main`: for such a step it does its work and ends the process.
pub fn init() {
    rimelight_update::init(|app| app);
}

pub struct Installed {
    updater: Arc<Updater>,
    /// Held during a check, so there is one at a time.
    downloaded: Mutex<Option<Box<UpdateInfo>>>,
    restart: AtomicBool,
}

/// This copy's updates. `None` for one that isn't installed, such as `cargo run`.
pub fn installed() -> Option<Arc<Installed>> {
    let updater = Updater::from_http_env(FEED_ENV, FEED_URL)?;
    Some(Arc::new(Installed {
        updater,
        downloaded: Mutex::default(),
        restart: AtomicBool::new(false),
    }))
}

impl Installed {
    /// Installs the downloaded version, if there is one. Call it last: the player asked to restart, or the app is closing.
    pub fn finish(&self) {
        // A check still running has nothing ready, and closing doesn't wait for it.
        let Ok(downloaded) = self.downloaded.try_lock() else {
            return;
        };
        let Some(info) = downloaded.as_ref() else {
            return;
        };
        if !self.restart.load(Ordering::SeqCst) {
            self.updater.apply_on_exit(info);
        } else if let Err(reason) = self.updater.apply_now(info) {
            rimelight_platform::log_line(&format!("updates: {reason}"));
        }
    }
}

impl Updates for Installed {
    fn check(&self) -> Result<Option<String>, String> {
        let mut downloaded = self
            .downloaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if downloaded.is_none() {
            match self.updater.check_and_download(&|_| {}) {
                Outcome::UpToDate => {}
                Outcome::Ready(info) => *downloaded = Some(info),
                Outcome::Failed(reason) => return Err(reason),
            }
        }
        Ok(downloaded
            .as_ref()
            .map(|info| info.TargetFullRelease.Version.clone()))
    }

    fn restart_after_close(&self) {
        self.restart.store(true, Ordering::SeqCst);
    }
}
