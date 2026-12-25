//! The set-up window for a copy that is not set up yet: the owner signs in to Cloudflare, the backend is set up in that
//! account, and the settings are saved. The same steps as `personal_desktop setup`, with the window showing progress.
//!
//! The sign-in and the set-up block (they wait for the browser and call the API), so they run on a worker thread and
//! write their progress into the window with `upgrade_in_event_loop`.

use std::path::{Path, PathBuf};

use slint::ComponentHandle;
use std::sync::{Arc, Mutex};

use rimelight_personal_core::SessionStore;
use rimelight_personal_core::cf_oauth;
use rimelight_personal_core::cloudflare_api::{BearerCloudflare, only_account, user_email};
use rimelight_personal_core::provision::{Plan, UpdatePlan, apply_update, check_update, provision};
use rimelight_personal_core::settings::{self, Settings};
use rimelight_personal_core::{InstanceConfig, signin::open_system_browser};
use rimelight_personal_ui_slint::shell::{BackendOutcome, BackendStep};

use crate::windows_ui::{SelectItem, SelectNav, SetupWindow, WindowCtl};

/// The Select rules for the set-up window's sending-mail picker (`SelectNav` answers its label and keys).
mod select_glue {
    use super::{SelectItem, SelectNav};

    rimelight_ui_kit::wire_select!(SelectItem, SelectNav);
}

/// Where the Worker bundle is, next to the installed app. Set-up reads it from there.
pub(crate) fn bundle_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("worker").join("fetch.js")))
        .unwrap_or_else(|| PathBuf::from("worker/fetch.js"))
}

/// Shows the set-up window and returns once the copy is set up. An error means the owner closed the window first.
pub fn run() -> Result<InstanceConfig, String> {
    let path = settings::settings_path()
        .ok_or_else(|| "no settings folder on this computer".to_owned())?;
    let ui = SetupWindow::new().map_err(|e| e.to_string())?;
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    rimelight_platform::wire_frame!(ui, WindowCtl);
    select_glue::wire_nav(&ui.global::<SelectNav>());
    let finished: Arc<Mutex<Option<Settings>>> = Arc::new(Mutex::new(None));

    {
        let weak = ui.as_weak();
        let finished = finished.clone();
        ui.on_start(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_failed(false);
            ui.set_busy(true);
            ui.set_status(
                "Opening the Cloudflare sign-in page. Sign in and approve access in your browser."
                    .into(),
            );
            let (sending_enabled, mail_domains) = mail_values(
                ui.get_sending_choice(),
                ui.get_mail_domain().as_str(),
                ui.get_turn_off_domains(),
            );

            let weak = weak.clone();
            let finished = finished.clone();
            let path = path.clone();
            std::thread::spawn(move || {
                let progress = |message: &str| {
                    let message = message.to_owned();
                    let _ = weak.upgrade_in_event_loop(move |ui| ui.set_status(message.into()));
                };
                match set_up(&bundle_path(), mail_domains, sending_enabled, &progress) {
                    Ok((saved, pending)) => match settings::save(&path, &saved) {
                        Ok(()) => {
                            // A sign-in kept from before this set-up belongs to another instance: sign in again.
                            let _ = rimelight_personal_core::auth::KeyringStore.clear();
                            *finished.lock().unwrap_or_else(|p| p.into_inner()) = Some(saved);
                            match mail_pending_note(&pending) {
                                // Mail is still being set up: the window stays open with the note until the owner closes it.
                                Some(note) => {
                                    let _ = weak.upgrade_in_event_loop(move |ui| {
                                        ui.set_busy(false);
                                        ui.set_status(note.into());
                                    });
                                }
                                None => {
                                    let _ = weak.upgrade_in_event_loop(|ui| {
                                        let _ = ui.hide();
                                    });
                                }
                            }
                        }
                        Err(e) => fail(&weak, e),
                    },
                    Err(e) => fail(&weak, e),
                }
            });
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_quit(move || {
            if let Some(ui) = weak.upgrade() {
                let _ = ui.hide();
            }
        });
    }

    ui.show().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    rimelight_platform::center_window(&ui);
    ui.run().map_err(|e| e.to_string())?;

    let saved = finished
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .ok_or_else(|| "set-up was not finished".to_owned())?;
    saved.to_instance()
}

/// Shows an error in the window and lets the owner try again.
fn fail(weak: &slint::Weak<SetupWindow>, message: String) {
    let _ = weak.upgrade_in_event_loop(move |ui| {
        ui.set_failed(true);
        ui.set_busy(false);
        ui.set_status(message.into());
    });
}

/// The mail domains the owner typed: separated by commas or spaces, lower-cased. Empty for no mail.
fn parse_domains(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .map(|domain| domain.trim().to_lowercase())
        .filter(|domain| !domain.is_empty())
        .collect()
}

/// The sending choice in the window: keep what the deployed Worker has, turn sending on, or turn it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendingChoice {
    Keep,
    On,
    Off,
}

impl SendingChoice {
    /// The combo box's index: 0 keeps the current setting, 1 is on, 2 is off. Any other index keeps it too.
    fn from_index(index: i32) -> Self {
        match index {
            1 => Self::On,
            2 => Self::Off,
            _ => Self::Keep,
        }
    }

    /// The `sending_enabled` value of the plan: None keeps the deployed Worker's setting.
    fn plan_value(self) -> Option<bool> {
        match self {
            Self::Keep => None,
            Self::On => Some(true),
            Self::Off => Some(false),
        }
    }
}

/// The mail values the set-up sends, from the window. `sending_index` is the sending choice's index. The domains:
/// turning them off sends an empty list (the app's domain list is cleared); typed domains replace the list; empty text
/// sends no value, so the deployed Worker keeps its domains.
fn mail_values(
    sending_index: i32,
    domains_text: &str,
    turn_off_domains: bool,
) -> (Option<bool>, Option<Vec<String>>) {
    let mail_domains = if turn_off_domains {
        Some(Vec::new())
    } else {
        Some(parse_domains(domains_text)).filter(|d| !d.is_empty())
    };
    (
        SendingChoice::from_index(sending_index).plan_value(),
        mail_domains,
    )
}

/// Updates the backend the saved settings point at, to the Worker bundle this app ships with. Signs in to Cloudflare (one browser
/// sign-in), checks the backend, asks the owner to confirm the permanent deletions when there are any, then applies the update.
/// Settings and the keychain sign-in are not touched. Runs on a worker thread: it blocks on the browser and the network.
pub(crate) fn update_backend(
    bundle: &[u8],
    instance: &InstanceConfig,
    progress: &dyn Fn(BackendStep),
    confirm: &dyn Fn(&[String]) -> bool,
) -> Result<BackendOutcome, String> {
    progress(BackendStep::SignIn);
    let session = cf_oauth::sign_in(open_system_browser).map_err(|e| e.to_string())?;
    let cf = BearerCloudflare::new(session.token);
    // The account the backend was set up in: the only one this sign-in can see.
    let account_id = only_account(&cf).map_err(|e| e.to_string())?;

    progress(BackendStep::Checking);
    let ready = check_update(
        &cf,
        UpdatePlan {
            account_id,
            bundle: bundle.to_vec(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            api_base: instance.api_base.clone(),
            access_aud: instance.access_aud.clone(),
        },
    )
    .map_err(|e| e.to_string())?;

    if !ready.deletes().is_empty() && !confirm(ready.deletes()) {
        return Ok(BackendOutcome::Cancelled);
    }

    progress(BackendStep::Updating);
    apply_update(&cf, &ready).map_err(|e| e.to_string())?;
    Ok(BackendOutcome::Updated)
}

/// The note the window shows while a mail domain's routing is not ready yet: one line per domain. None when all are ready.
fn mail_pending_note(domains: &[String]) -> Option<String> {
    if domains.is_empty() {
        return None;
    }
    Some(
        domains
            .iter()
            .map(|domain| {
                format!("DNS for {domain} is still being set up. Mail will start arriving when it's ready.")
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Signs in, sets up the backend in the account, and returns the settings to save, with the mail domains still being set
/// up. `progress` gets a line per step.
fn set_up(
    bundle: &Path,
    mail_domains: Option<Vec<String>>,
    sending_enabled: Option<bool>,
    progress: &dyn Fn(&str),
) -> Result<(Settings, Vec<String>), String> {
    let bundle = std::fs::read(bundle).map_err(|_| {
        format!(
            "The Worker bundle is missing ({}). Reinstall Rimelight Personal.",
            bundle.display()
        )
    })?;

    let session = cf_oauth::sign_in(open_system_browser).map_err(|e| e.to_string())?;
    progress("Setting up the backend in your Cloudflare account. This takes a minute.");

    let cf = BearerCloudflare::new(session.token);
    let email = user_email(&cf).map_err(|e| e.to_string())?;
    // The Allow page chose the account, so the token covers only that one.
    let account_id = only_account(&cf).map_err(|e| e.to_string())?;
    let plan = Plan {
        account_id,
        owner_email: email,
        bundle,
        sending_enabled,
        mail_domains,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
    };
    let out = provision(&cf, &plan).map_err(|e| e.to_string())?;
    progress("Saving the connection.");

    let pending = out.mail_pending;
    let saved = Settings::new(out.api_base, out.access_aud, out.team_domain);
    Ok((saved, pending))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_choice_keeps_the_sending_setting() {
        assert_eq!(SendingChoice::from_index(0).plan_value(), None);
        assert_eq!(SendingChoice::from_index(-1).plan_value(), None);
        assert_eq!(SendingChoice::from_index(7).plan_value(), None);
    }

    #[test]
    fn on_and_off_send_their_value() {
        assert_eq!(SendingChoice::from_index(1).plan_value(), Some(true));
        assert_eq!(SendingChoice::from_index(2).plan_value(), Some(false));
    }

    #[test]
    fn an_empty_domain_field_keeps_the_domains() {
        assert_eq!(mail_values(0, "", false), (None, None));
        assert_eq!(mail_values(0, "  , ", false), (None, None));
    }

    #[test]
    fn typed_domains_replace_the_list_lower_cased() {
        assert_eq!(
            mail_values(1, "Example.com, example.org", false),
            (
                Some(true),
                Some(vec!["example.com".to_owned(), "example.org".to_owned()])
            )
        );
    }

    #[test]
    fn turning_off_the_domains_sends_an_empty_list_whatever_the_field_says() {
        assert_eq!(mail_values(2, "", true), (Some(false), Some(Vec::new())));
        assert_eq!(
            mail_values(0, "example.com", true),
            (None, Some(Vec::new()))
        );
    }

    #[test]
    fn a_pending_domain_is_named_in_the_note() {
        assert_eq!(mail_pending_note(&[]), None);
        assert_eq!(
            mail_pending_note(&["example.com".to_owned()]).as_deref(),
            Some(
                "DNS for example.com is still being set up. Mail will start arriving when it's ready."
            )
        );
    }
}
