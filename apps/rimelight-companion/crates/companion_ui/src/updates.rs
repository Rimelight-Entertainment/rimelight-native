//! New versions of an installed copy: looked for at the start and every half hour, and from About. The app opens at once and works
//! without a connection, so a check that fails says so only in About. A downloaded version is installed when the app
//! closes, or at once from its notice.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use companion_core::Language;
use rimelight_ui_kit::toast::{Dismiss, Toast, Tone, announce_toast};
use slint::{ComponentHandle, Weak};

use crate::generated::{AppWindow, Shell};
use crate::pages;

const EVERY: Duration = Duration::from_secs(30 * 60);

/// What an installed copy can do about new versions. The desktop app gives it, as it knows the installer.
pub trait Updates: Send + Sync {
    /// Looks for a new version and downloads it. Blocks. `None` when this is the newest one.
    fn check(&self) -> Result<Option<String>, String>;
    /// Opens the app again, in the downloaded version, once it has closed.
    fn restart_after_close(&self);
}

/// Starts looking for new versions. Without `updates`, this copy isn't an installed one.
pub(crate) fn start(ui: &AppWindow, updates: Option<Arc<dyn Updates>>) {
    let shell = ui.global::<Shell>();
    shell.set_about_can_check(updates.is_some());
    let Some(updates) = updates else { return };
    // Whether the player has been told of the downloaded version. There is one notice, whichever check found it.
    let told = Arc::new(AtomicBool::new(false));
    {
        let (weak, updates, told) = (ui.as_weak(), updates.clone(), told.clone());
        shell.on_about_check_requested(move || {
            let Some(ui) = weak.upgrade() else { return };
            let shell = ui.global::<Shell>();
            shell.set_about_checking(true);
            let checking =
                pages::language().pick("Checking for updates…", "Procurando atualizações…");
            shell.set_about_status(checking.into());
            let (weak, updates, told) = (weak.clone(), updates.clone(), told.clone());
            std::thread::spawn(move || {
                let found = look(&weak, &updates, &told);
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    let shell = ui.global::<Shell>();
                    shell.set_about_checking(false);
                    shell.set_about_status(answer(pages::language(), &found).into());
                });
            });
        });
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        while !told.load(Ordering::SeqCst) {
            let _ = look(&weak, &updates, &told);
            std::thread::sleep(EVERY);
        }
    });
}

/// One check. A version it downloads is announced, once.
fn look(
    ui: &Weak<AppWindow>,
    updates: &Arc<dyn Updates>,
    told: &AtomicBool,
) -> Result<Option<String>, String> {
    let found = updates.check();
    match &found {
        Ok(Some(version)) if !told.swap(true, Ordering::SeqCst) => {
            let (version, updates) = (version.clone(), updates.clone());
            let _ = ui.upgrade_in_event_loop(move |ui| announce(&ui, &version, updates));
        }
        Err(reason) => rimelight_platform::log_line(&format!("updates: {reason}")),
        _ => {}
    }
    found
}

fn announce(ui: &AppWindow, version: &str, updates: Arc<dyn Updates>) {
    let language = pages::language();
    let title = language.pick("Update ready", "Atualização pronta");
    let mut toast = Toast::new(Tone::Info, title, language.pick("Close", "Fechar"));
    toast.description = ready(language, version);
    toast.dismiss = Dismiss::Never;
    let weak = ui.as_weak();
    let restart = move || {
        let Some(ui) = weak.upgrade() else { return };
        updates.restart_after_close();
        // Closing saves the tabs and the settings first.
        ui.global::<Shell>().invoke_quit_clicked();
    };
    toast.action = Some((
        language.pick("Restart", "Reiniciar").to_owned(),
        Box::new(restart),
    ));
    announce_toast(toast);
}

fn ready(language: Language, version: &str) -> String {
    match language {
        Language::English => format!(
            "Version {version} is downloaded. Restart to use it, or it installs when you close the app."
        ),
        Language::Portuguese => format!(
            "A versão {version} foi baixada. Reinicie para usá-la, ou ela será instalada quando você fechar o aplicativo."
        ),
    }
}

/// What About says after a check.
fn answer(language: Language, found: &Result<Option<String>, String>) -> String {
    match found {
        Ok(Some(version)) => ready(language, version),
        Ok(None) => language
            .pick(
                "You have the latest version.",
                "Você tem a versão mais recente.",
            )
            .to_owned(),
        Err(_) => language
            .pick(
                "Couldn't check for updates. Check your connection and try again.",
                "Não foi possível procurar atualizações. Verifique sua conexão e tente de novo.",
            )
            .to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_tells_the_version_and_hides_the_reason_of_a_failure() {
        let found = Ok(Some("0.2.0".to_owned()));
        for language in [Language::English, Language::Portuguese] {
            assert!(answer(language, &found).contains("0.2.0"));
            assert!(!answer(language, &Err("dns 11001".to_owned())).contains("11001"));
        }
    }
}
