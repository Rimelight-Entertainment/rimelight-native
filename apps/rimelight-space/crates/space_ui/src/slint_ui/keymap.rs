//! Rimelight Space's keyboard shortcuts: its own catalogue, and the keymap the app runs. Every action belongs to this app:
//! the window's actions (`space.*`, scope `space.window`), and the page editor's actions (`space.editor.*`, scope
//! `space.editor`) that `rimelight_editor::editor_actions` makes. The user's overrides are read from the Space app-data
//! folder (`keybindings.json`), so a rebinding here never reaches another app.

use std::path::PathBuf;

use rimelight_editor::editor_actions;
use rimelight_keymap::{
    ActionDef, Keymap, KeymapError, Platform, SettingsRow, SettingsSection, press_chord,
};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};
use space_area_content::EDITOR_KEY_PREFIX;

use super::workspace::APP_FOLDER;
use super::{
    AppWindow, KeyboardShortcutChord, KeyboardShortcutRow, KeyboardShortcutSection, ShortcutItem,
    ShortcutSection,
};

/// The scope of the window's own keys. Only the Space window activates it.
pub const WINDOW_SCOPE: &str = "space.window";

/// Every action of Rimelight Space: the window's, then the page editor's.
pub fn catalogue() -> Vec<ActionDef> {
    let mut actions = window_actions();
    actions.extend(editor_actions(EDITOR_KEY_PREFIX));
    actions
}

/// The window's actions. Each is `space.` plus its local id, in the dialog group and with the label the shortcuts list shows.
fn window_actions() -> Vec<ActionDef> {
    let action = |local: &str, group: &str, label: &str, windows: &[&str], mac: &[&str]| {
        ActionDef::new(
            &format!("space.{local}"),
            WINDOW_SCOPE,
            group,
            label,
            windows,
            mac,
        )
    };
    let mut actions = vec![
        action(
            "command-palette",
            "Navigation",
            "Open the command palette",
            &["Ctrl+K"],
            &["Ctrl+K"],
        ),
        action(
            "show-shortcuts",
            "Navigation",
            "Show this list",
            &["?"],
            &["?"],
        ),
    ];
    for number in 1..=9 {
        let local = format!("switch-workspace-{number}");
        let label = format!("Switch to workspace {number}");
        let chord = format!("Ctrl+Alt+{number}");
        actions.push(action(&local, "Navigation", &label, &[&chord], &[&chord]));
    }
    actions.extend([
        action(
            "cycle-theme",
            "Navigation",
            "Cycle the theme: system, light, dark",
            // Planned: no key yet (Ctrl+Alt+T is the new workspace shortcut).
            &[],
            &[],
        ),
        // Both spellings: the plus key is typed with Shift on most layouts, and the zoom handler takes either.
        action(
            "zoom-in",
            "Window",
            "Zoom the interface in (10 percent)",
            &["Ctrl+=", "Ctrl++"],
            &["Ctrl+=", "Ctrl++"],
        ),
        action(
            "zoom-out",
            "Window",
            "Zoom the interface out (10 percent)",
            &["Ctrl+-"],
            &["Ctrl+-"],
        ),
        action(
            "quick-action",
            "Create",
            "Open the quick action menu",
            &["Ctrl+Alt+N"],
            &["Ctrl+Alt+N"],
        ),
        action(
            "new-workspace",
            "Create",
            "New workspace",
            &["Ctrl+Alt+T"],
            &["Ctrl+Alt+T"],
        ),
        // On Windows Ctrl+[ arrives as Escape and does not go back, so only macOS lists it (IA section 9).
        action(
            "back",
            "Panes",
            "Back in the current page tab",
            &["Alt+Left"],
            &["Alt+Left", "Ctrl+["],
        ),
        action(
            "forward",
            "Panes",
            "Forward in the current page tab",
            &["Alt+Right", "Ctrl+]"],
            &["Alt+Right", "Ctrl+]"],
        ),
        action(
            "reopen-tab",
            "Panes",
            "Reopen the last closed page tab",
            &["Ctrl+Alt+Shift+T"],
            &["Ctrl+Alt+Shift+T"],
        ),
        action(
            "close-workspace",
            "Panes",
            "Close the active workspace",
            &["Ctrl+Alt+W"],
            &["Ctrl+Alt+W"],
        ),
        action(
            "reopen-workspace",
            "Panes",
            "Reopen the last closed workspace",
            &["Ctrl+Alt+Shift+W"],
            &["Ctrl+Alt+Shift+W"],
        ),
        action("fullscreen", "Window", "Fullscreen", &["F11"], &["F11"]),
        action("pin-on-top", "Window", "Pin on top", &["F12"], &["F12"]),
        // Android's Back key closes the topmost overlay, then steps the page history back.
        action(
            "system-back",
            "Navigation",
            "Android Back: close the open overlay, then go back",
            &["Back"],
            &["Back"],
        ),
    ]);
    actions
}

/// The shortcuts dialog's rows: every scope of the running keymap, grouped as the catalogue groups them, each action with
/// the keys it has now (the user's overrides on top). Rust builds the dialog's model from this (app_shell.rs).
pub fn shortcut_sections() -> ModelRc<ShortcutSection> {
    let keymap = rimelight_keymap::current();
    let sections = keymap.dialog_sections(&keymap.scopes());
    let rows_of = |section: rimelight_keymap::DialogSection| ShortcutSection {
        title: section.title.into(),
        rows: model(
            section
                .rows
                .into_iter()
                .map(|row| ShortcutItem {
                    label: row.label.into(),
                    alternatives: model(
                        row.bindings
                            .into_iter()
                            .map(|caps| model(caps.into_iter().map(SharedString::from).collect()))
                            .collect(),
                    ),
                })
                .collect(),
        ),
    };
    model(sections.into_iter().map(rows_of).collect())
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// The keybindings file in the Space app-data folder. None without an app-data folder (the defaults apply).
fn keybindings_file() -> Option<PathBuf> {
    rimelight_shell::workspace::app_data_dir()
        .map(|dir| dir.join(APP_FOLDER).join("keybindings.json"))
}

/// Makes the running keymap Space's catalogue with the user's overrides on top. Call once at startup, before any window
/// or page opens. A broken overrides file is logged and the defaults stay.
pub fn load() {
    let mut keymap = Keymap::new(catalogue(), Platform::current());
    if let Some(path) = keybindings_file()
        && let Ok(text) = std::fs::read_to_string(&path)
        && let Err(err) = keymap.load_overrides(&text)
    {
        eprintln!("rimelight-space: {err}; using the default keys");
    }
    rimelight_keymap::set_current(keymap);
}

/// Makes a change to the running keymap and saves it to `keybindings.json`. Without an app-data folder the change lasts for
/// this run only.
fn apply_change(
    change: impl FnOnce(&mut Keymap) -> Result<(), KeymapError>,
) -> std::io::Result<()> {
    match keybindings_file() {
        Some(path) => rimelight_keymap::change_current(&path, change),
        None => {
            let mut keymap = rimelight_keymap::current();
            change(&mut keymap).map_err(std::io::Error::other)?;
            rimelight_keymap::set_current(keymap);
            Ok(())
        }
    }
}

/// Fills the Keyboard shortcuts section of the Settings sheet from the running keymap, keeping the rows that match `query`.
fn refresh_settings(ui: &AppWindow, query: &str) {
    let keymap = rimelight_keymap::current();
    let sections = keymap
        .settings_sections(query)
        .into_iter()
        .map(settings_section)
        .collect();
    ui.set_keyboard_sections(model(sections));
    ui.set_keyboard_any_changed(keymap.any_overridden());
}

fn settings_section(section: SettingsSection) -> KeyboardShortcutSection {
    KeyboardShortcutSection {
        title: section.title.into(),
        rows: model(section.rows.into_iter().map(settings_row).collect()),
    }
}

fn settings_row(row: SettingsRow) -> KeyboardShortcutRow {
    KeyboardShortcutRow {
        id: row.id.into(),
        label: row.label.into(),
        chords: model(
            row.chords
                .into_iter()
                .map(|keys| KeyboardShortcutChord {
                    keys: model(keys.into_iter().map(SharedString::from).collect()),
                })
                .collect(),
        ),
        is_default: row.is_default,
        conflict: row.conflict.into(),
    }
}

/// Applies a keyboard change from the Settings sheet, then shows the list again with the search text it had.
fn change_keys(
    ui: &AppWindow,
    query: &str,
    change: impl FnOnce(&mut Keymap) -> Result<(), KeymapError>,
) {
    if let Err(err) = apply_change(change) {
        rimelight_ui_kit::toast::announce(
            rimelight_ui_kit::toast::Tone::Danger,
            format!("Couldn't save keyboard shortcuts: {err}"),
        );
    }
    super::app_shell::refresh_shortcuts(ui);
    refresh_settings(ui, query);
}

fn with_window(weak: &slint::Weak<AppWindow>, f: impl FnOnce(&AppWindow)) {
    if let Some(ui) = weak.upgrade() {
        f(&ui);
    }
}

/// Answers the Keyboard shortcuts section of the Settings sheet (ui/app.slint). It fills the list, and each change (a new
/// key, a reset, a reset of all) is applied, saved and shown again. The callbacks keep a weak handle to the window.
pub fn wire_settings(ui: &AppWindow) {
    refresh_settings(ui, "");
    let weak = ui.as_weak();
    ui.on_keyboard_opened({
        let weak = weak.clone();
        move || with_window(&weak, |ui| refresh_settings(ui, ""))
    });
    ui.on_keyboard_search({
        let weak = weak.clone();
        move |query| with_window(&weak, |ui| refresh_settings(ui, &query))
    });
    ui.on_keyboard_binding_set({
        let weak = weak.clone();
        move |id, key, control, alt, shift, meta, query| {
            with_window(&weak, |ui| {
                let chord = press_chord(&key, control, alt, shift, meta, Platform::current());
                change_keys(ui, &query, |keymap| keymap.set_binding(&id, vec![chord]));
            })
        }
    });
    ui.on_keyboard_reset({
        let weak = weak.clone();
        move |id, query| {
            with_window(&weak, |ui| {
                change_keys(ui, &query, |keymap| {
                    keymap.reset(&id);
                    Ok(())
                })
            })
        }
    });
    ui.on_keyboard_reset_all(move |query| {
        with_window(&weak, |ui| {
            change_keys(ui, &query, |keymap| {
                keymap.reset_all();
                Ok(())
            })
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimelight_keymap::Chord;

    #[test]
    fn defaults_parse() {
        for def in catalogue() {
            for text in def.windows.iter().chain(def.mac.iter()) {
                assert!(
                    Chord::parse(text).is_some(),
                    "{} has an unparsable default {text}",
                    def.id
                );
            }
        }
    }

    #[test]
    fn no_conflicts_within_a_scope() {
        for platform in [Platform::Other, Platform::Mac] {
            let keymap = Keymap::new(catalogue(), platform);
            assert!(keymap.conflicts().is_empty(), "{:?}", keymap.conflicts());
        }
    }

    #[test]
    fn every_action_is_space_s_own() {
        for def in catalogue() {
            assert!(
                def.id.starts_with("space."),
                "{} is not a space action",
                def.id
            );
            assert!(
                def.scope.starts_with("space."),
                "{} has scope {}",
                def.id,
                def.scope
            );
        }
    }
}
