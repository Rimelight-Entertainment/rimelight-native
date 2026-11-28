//! Glue for the Profile route (`ui/pages/profile.slint`). The person is read with `ApiClient::me`. The name, the avatar and the
//! presence are saved with `ApiClient::update_settings`, which answers the full settings row; the page is refreshed from it.
//! Each answer comes back to the Slint event loop, the only thread that touches the window.

use std::sync::Arc;

use rimelight_personal_core::api::{ApiClient, ApiError, Me, UserSettings, UserSettingsPatch};
use slint::ComponentHandle as _;

use crate::generated::{AppWindow, ProfileState};

/// The presence values of ProfileState.presence, in the account menu's order. The server stores the name.
const PRESENCE_NAMES: [&str; 3] = ["online", "away", "busy"];

/// The Profile page of the shell: the person, shown and saved through the API.
pub struct Profile {
    ui: slint::Weak<AppWindow>,
    api: Arc<ApiClient>,
}

impl Profile {
    /// Connects `ui` to the API and answers the presence pick and the save. Nothing is fetched until [`Profile::activate`].
    pub fn new(ui: &AppWindow, api: Arc<ApiClient>) -> Self {
        let state = ui.global::<ProfileState>();
        state.set_presence(0);

        let weak = ui.as_weak();

        let presence_api = api.clone();
        let presence_weak = weak.clone();
        state.on_presence_picked(move |value| {
            let Some(ui) = presence_weak.upgrade() else {
                return;
            };
            let index = value.clamp(0, PRESENCE_NAMES.len() as i32 - 1);
            ui.global::<ProfileState>().set_presence(index);
            let patch = UserSettingsPatch {
                presence: Some(presence_name(index)),
                ..Default::default()
            };
            save(&presence_api, &presence_weak, &patch);
        });

        let save_api = api.clone();
        let save_weak = weak.clone();
        state.on_save_requested(move |name, avatar| {
            let name = name.trim();
            if name.is_empty() {
                return;
            }
            // An empty avatar clears the picture, as the server reads Some("").
            let patch = UserSettingsPatch {
                display_name: Some(name),
                avatar_url: Some(avatar.trim()),
                ..Default::default()
            };
            save(&save_api, &save_weak, &patch);
        });

        Self { ui: weak, api }
    }

    /// The shell calls this when the Profile route opens: the person is read again from the server.
    pub fn activate(&self) {
        let weak = self.ui.clone();
        self.api.me(move |result| {
            let _ = weak.upgrade_in_event_loop(move |ui| match result {
                Ok(me) => show_me(&ui, &me),
                Err(error) => fail(&ui, 2, &error),
            });
        });
    }
}

/// Saves `patch`. The server's full row refreshes the page; a failed save shows the reason. The patch is only read while the
/// request is built.
fn save(api: &ApiClient, weak: &slint::Weak<AppWindow>, patch: &UserSettingsPatch<'_>) {
    let weak = weak.clone();
    api.update_settings(patch, move |result| {
        let _ = weak.upgrade_in_event_loop(move |ui| match result {
            Ok(settings) => show_settings(&ui, &settings),
            Err(error) => fail(&ui, 1, &error),
        });
    });
}

/// Fills the form from the person read with `me`.
fn show_me(ui: &AppWindow, me: &Me) {
    let state = ui.global::<ProfileState>();
    let name = me.display_name.clone().unwrap_or_default();
    state.set_initials(initials(&name).into());
    state.set_name(name.as_str().into());
    state.set_name_draft(name.as_str().into());
    state.set_email(me.email.as_str().into());
    state.set_avatar_draft(me.avatar_url.clone().unwrap_or_default().into());
    state.set_presence(presence_index(&me.presence));
    state.set_status_code(0);
    state.set_status_detail("".into());
}

/// Refreshes the form from the settings row a save answered with.
fn show_settings(ui: &AppWindow, settings: &UserSettings) {
    let state = ui.global::<ProfileState>();
    let name = settings.display_name.clone().unwrap_or_default();
    state.set_initials(initials(&name).into());
    state.set_name(name.as_str().into());
    state.set_name_draft(name.as_str().into());
    state.set_avatar_draft(settings.avatar_url.clone().unwrap_or_default().into());
    state.set_presence(presence_index(&settings.presence));
    state.set_status_code(0);
    state.set_status_detail("".into());
}

/// Shows a failure: 1 when a save failed, 2 when the person could not be read.
fn fail(ui: &AppWindow, code: i32, error: &ApiError) {
    let state = ui.global::<ProfileState>();
    state.set_status_detail(error.to_string().into());
    state.set_status_code(code);
}

/// The server's name for a presence index (clamped to the picker's range).
pub fn presence_name(index: i32) -> &'static str {
    PRESENCE_NAMES[index.clamp(0, PRESENCE_NAMES.len() as i32 - 1) as usize]
}

/// The picker's index for a server presence name. Offline is never picked here, so anything unknown shows as online.
pub fn presence_index(name: &str) -> i32 {
    PRESENCE_NAMES
        .iter()
        .position(|known| *known == name)
        .map_or(0, |i| i as i32)
}

/// The initials of a name: the first letter of the first two words, upper case ("Ana Lima" -> "AL"). A blank name gives "".
pub fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{initials, presence_index, presence_name};

    #[test]
    fn initials_come_from_the_first_two_words() {
        assert_eq!(initials("ana lima"), "AL");
        assert_eq!(initials("  Ana  Maria Lima "), "AM");
        assert_eq!(initials("Ana"), "A");
        assert_eq!(initials(""), "");
    }

    #[test]
    fn presence_round_trips_and_unknown_names_show_as_online() {
        for index in 0..3 {
            assert_eq!(presence_index(presence_name(index)), index);
        }
        assert_eq!(presence_index("offline"), 0);
        assert_eq!(presence_name(9), "busy");
    }
}
