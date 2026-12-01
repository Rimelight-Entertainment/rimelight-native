//! Glue for the Settings route (`ui/pages/settings.slint`). The option labels are translated in the .slint file; this file only
//! fills the time zone list and moves values between the page and the server. Each value is read with
//! `ApiClient::user_settings` and each pick is saved with `ApiClient::update_settings`, which answers the full row. The page is
//! refreshed from that row. Theme and zoom are also applied to the Tokens global through the shared theme setters. Each answer
//! comes back to the Slint event loop, the only thread that touches the window.

use std::sync::Arc;

use rimelight_personal_core::api::{ApiClient, ApiError, UserSettings, UserSettingsPatch};
use rimelight_ui_kit::theme::{Mode, TextScale};
use slint::{ComponentHandle as _, Model as _, ModelRc, VecModel};

use crate::generated::{AppWindow, SelectOption, SettingsState};
use crate::theme;

/// The IANA zones the Time zone list offers. The server accepts any IANA name; a zone the account already has that is not
/// in this list is added when the settings load (see [`show`]).
pub const TIMEZONES: &[&str] = &[
    "UTC",
    "Pacific/Honolulu",
    "America/Anchorage",
    "America/Los_Angeles",
    "America/Denver",
    "America/Chicago",
    "America/New_York",
    "America/Mexico_City",
    "America/Sao_Paulo",
    "Atlantic/Azores",
    "Europe/Lisbon",
    "Europe/London",
    "Europe/Madrid",
    "Europe/Paris",
    "Europe/Berlin",
    "Europe/Rome",
    "Europe/Amsterdam",
    "Europe/Athens",
    "Europe/Helsinki",
    "Europe/Istanbul",
    "Europe/Moscow",
    "Africa/Cairo",
    "Africa/Lagos",
    "Africa/Johannesburg",
    "Asia/Dubai",
    "Asia/Karachi",
    "Asia/Kolkata",
    "Asia/Bangkok",
    "Asia/Shanghai",
    "Asia/Tokyo",
    "Asia/Seoul",
    "Australia/Perth",
    "Australia/Sydney",
    "Pacific/Auckland",
];

/// The Settings page of the shell: the values read from the server and each pick saved back.
pub struct Settings {
    ui: slint::Weak<AppWindow>,
    api: Arc<ApiClient>,
}

impl Settings {
    /// Connects `ui` to the API and fills the time zone list. Nothing is fetched until [`Settings::activate`].
    pub fn new(ui: &AppWindow, api: Arc<ApiClient>) -> Self {
        let state = ui.global::<SettingsState>();
        let zones: Vec<SelectOption> = TIMEZONES.iter().map(|z| option(z, z)).collect();
        state.set_timezone_options(ModelRc::new(VecModel::from(zones)));

        let weak = ui.as_weak();

        state.on_theme_picked({
            let (weak, api) = (weak.clone(), api.clone());
            move |value| {
                let Some(ui) = weak.upgrade() else { return };
                theme::set_mode(&ui, mode_of(&value));
                crate::shell::sync_menu_theme(mode_of(&value));
                let patch = UserSettingsPatch {
                    theme: Some(value.as_str()),
                    ..Default::default()
                };
                save(&api, &weak, &patch, false);
            }
        });

        state.on_zoom_picked({
            let (weak, api) = (weak.clone(), api.clone());
            move |value| {
                let Some(ui) = weak.upgrade() else { return };
                let Ok(percent) = value.parse::<u32>() else {
                    return;
                };
                theme::set_text_scale(&ui, scale_of(percent));
                let patch = UserSettingsPatch {
                    zoom: Some(percent),
                    ..Default::default()
                };
                save(&api, &weak, &patch, false);
            }
        });

        state.on_language_picked({
            let (weak, api) = (weak.clone(), api.clone());
            move |value| {
                // The same change as the status bar's Language menu: the translation applies now, then the choice is saved.
                if let Some(ui) = weak.upgrade() {
                    crate::shell::apply_language(&ui, &value);
                }
                let patch = UserSettingsPatch {
                    language: Some(value.as_str()),
                    ..Default::default()
                };
                save(&api, &weak, &patch, false);
            }
        });

        state.on_timezone_picked({
            let (weak, api) = (weak.clone(), api.clone());
            move |zone| {
                let Some(ui) = weak.upgrade() else { return };
                ui.global::<SettingsState>().set_timezone_busy(true);
                let patch = UserSettingsPatch {
                    timezone: Some(zone.as_str()),
                    ..Default::default()
                };
                save(&api, &weak, &patch, true);
            }
        });

        state.on_notify_changed({
            let (weak, api) = (weak.clone(), api.clone());
            move |key, on| {
                let mut patch = UserSettingsPatch::default();
                match key.as_str() {
                    "tasks" => patch.notify_tasks = Some(on),
                    "inbox" => patch.notify_inbox = Some(on),
                    "digest" => patch.notify_digest = Some(on),
                    _ => return,
                }
                save(&api, &weak, &patch, false);
            }
        });

        // Web only: the browser asks for notification permission from this click. Desktop shows no button.
        state.set_show_notification_permission(cfg!(target_arch = "wasm32"));
        state.on_notification_permission_requested(
            rimelight_platform::request_notification_permission,
        );

        Self { ui: weak, api }
    }

    /// The shell calls this when the Settings route opens: every value is read again from the server.
    pub fn activate(&self) {
        let weak = self.ui.clone();
        self.api.user_settings(move |result| {
            let _ = weak.upgrade_in_event_loop(move |ui| match result {
                Ok(settings) => show(&ui, &settings),
                Err(error) => fail(&ui, 2, &error),
            });
        });
    }
}

/// Saves `patch`. The server's full row refreshes the page; a failed save shows the reason. `timezone` ends the time zone's
/// busy state. The patch is only read while the request is built, so it can be a borrowed value.
fn save(
    api: &ApiClient,
    weak: &slint::Weak<AppWindow>,
    patch: &UserSettingsPatch<'_>,
    timezone: bool,
) {
    let weak = weak.clone();
    api.update_settings(patch, move |result| {
        let _ = weak.upgrade_in_event_loop(move |ui| {
            if timezone {
                ui.global::<SettingsState>().set_timezone_busy(false);
            }
            match result {
                Ok(settings) => show(&ui, &settings),
                Err(error) => fail(&ui, 1, &error),
            }
        });
    });
}

/// Fills the page from the server's row and applies the theme and zoom.
fn show(ui: &AppWindow, settings: &UserSettings) {
    theme::set_mode(ui, mode_of(&settings.theme));
    crate::shell::sync_menu_theme(mode_of(&settings.theme));
    theme::set_text_scale(ui, scale_of(settings.zoom));

    let state = ui.global::<SettingsState>();
    state.set_theme(settings.theme.as_str().into());
    state.set_language(settings.language.as_str().into());
    state.set_zoom(settings.zoom.to_string().into());
    if !TIMEZONES.contains(&settings.timezone.as_str()) {
        let mut rows: Vec<SelectOption> = state.get_timezone_options().iter().collect();
        rows.push(option(&settings.timezone, &settings.timezone));
        state.set_timezone_options(ModelRc::new(VecModel::from(rows)));
    }
    state.set_timezone(settings.timezone.as_str().into());
    state.set_notify_tasks(settings.notify_tasks);
    state.set_notify_inbox(settings.notify_inbox);
    state.set_notify_digest(settings.notify_digest);
    state.set_status_code(0);
    state.set_status_detail("".into());
}

/// Shows a failure: 1 when a save failed, 2 when the settings could not be read.
fn fail(ui: &AppWindow, code: i32, error: &ApiError) {
    let state = ui.global::<SettingsState>();
    state.set_status_detail(error.to_string().into());
    state.set_status_code(code);
}

/// A select option with a label and no icon.
fn option(value: &str, label: &str) -> SelectOption {
    SelectOption {
        value: value.into(),
        label: label.into(),
        ..Default::default()
    }
}

/// The theme mode of a theme value. Anything but "light" or "dark" follows the system.
pub(crate) fn mode_of(value: &str) -> Mode {
    match value {
        "light" => Mode::Light,
        "dark" => Mode::Dark,
        _ => Mode::System,
    }
}

/// The text scale of a zoom percentage. The page offers 100, 125, 150 and 200; anything below 125 is 100 per cent.
pub(crate) fn scale_of(percent: u32) -> TextScale {
    match percent {
        200.. => TextScale::P200,
        150..=199 => TextScale::P150,
        125..=149 => TextScale::P125,
        _ => TextScale::P100,
    }
}
