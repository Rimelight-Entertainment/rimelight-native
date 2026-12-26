//! Rimelight Media's keyboard shortcuts: its own catalogue, and the keymap the app runs. Every action belongs to this app.
//! The scopes are the window's (`media.window`), each tab's (`media.image`, `media.markup`, `media.player`, `media.text`,
//! `media.files`), the snip overlay's (`media.capture`) and the OS-wide Print Screen keys (`media.system`). The user's
//! overrides are read from the app-data folder (`keybindings.json`), so a rebinding here never reaches another app.

use std::path::PathBuf;

use rimelight_keymap::{ActionDef, Keymap, Platform};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use crate::ui::{ShortcutItem, ShortcutSection};

/// The window's own keys, answered on every tab before the page's keys.
pub const WINDOW_SCOPE: &str = "media.window";
/// The picture tab (its view, and the picture's own keys).
pub const IMAGE_SCOPE: &str = "media.image";
/// Markup, while it is open with no text box.
pub const MARKUP_SCOPE: &str = "media.markup";
/// The audio and video player.
pub const PLAYER_SCOPE: &str = "media.player";
/// The text tab.
pub const TEXT_SCOPE: &str = "media.text";
/// The files tab.
pub const FILES_SCOPE: &str = "media.files";
/// The screenshot overlay (`capture.slint`).
pub const CAPTURE_SCOPE: &str = "media.capture";
/// The OS-wide Print Screen keys (registered with the operating system, see hotkeys.rs).
pub const SYSTEM_SCOPE: &str = "media.system";

/// An action whose keys are the same on Windows and on macOS (the primary modifier is Ctrl, which is Cmd on macOS).
fn same(id: &str, scope: &str, group: &str, label: &str, chords: &[&str]) -> ActionDef {
    ActionDef::new(id, scope, group, label, chords, chords)
}

/// Every action of Rimelight Media.
pub fn catalogue() -> Vec<ActionDef> {
    let mut actions = window_actions();
    actions.extend(image_actions());
    actions.extend(markup_actions());
    actions.extend(player_actions());
    actions.extend(text_actions());
    actions.extend(files_actions());
    actions.extend(capture_actions());
    actions.extend(system_actions());
    actions
}

fn window_actions() -> Vec<ActionDef> {
    vec![
        same(
            "media.open-file",
            WINDOW_SCOPE,
            "Everywhere",
            "Open a file",
            &["Ctrl+O"],
        ),
        same(
            "media.new-canvas",
            WINDOW_SCOPE,
            "Everywhere",
            "New 1920 x 1080 white canvas (on a text file: a new text file)",
            &["Ctrl+N"],
        ),
        same(
            "media.paste-canvas",
            WINDOW_SCOPE,
            "Everywhere",
            "Paste the clipboard picture as a new canvas",
            &["Ctrl+V"],
        ),
        same(
            "media.fullscreen",
            WINDOW_SCOPE,
            "Everywhere",
            "Full screen",
            &["F11"],
        ),
        same(
            "media.pin",
            WINDOW_SCOPE,
            "Everywhere",
            "Pin the window on top, or unpin it",
            &["F12"],
        ),
        same(
            "media.escape",
            WINDOW_SCOPE,
            "Everywhere",
            "Leave full screen, or leave the mode you are in",
            &["Escape"],
        ),
        same(
            "media.tab",
            WINDOW_SCOPE,
            "Everywhere",
            "Next or previous tab",
            &["Tab", "Shift+Tab"],
        ),
        same(
            "media.close-tab",
            WINDOW_SCOPE,
            "Everywhere",
            "Close the tab",
            &["Ctrl+W"],
        ),
        same(
            "media.reopen-tab",
            WINDOW_SCOPE,
            "Everywhere",
            "Reopen the last closed tab",
            &["Ctrl+Shift+T"],
        ),
        same(
            "media.show-shortcuts",
            WINDOW_SCOPE,
            "Everywhere",
            "Show or hide the shortcut list",
            &["Ctrl+?", "Ctrl+/"],
        ),
    ]
}

/// The picture tab. Shift is part of a chord: a shifted arrow or key with no entry here does nothing.
fn image_actions() -> Vec<ActionDef> {
    vec![
        same(
            "media.image.previous",
            IMAGE_SCOPE,
            "Image",
            "Previous picture in the folder",
            &["Left", "PgUp"],
        ),
        same(
            "media.image.next",
            IMAGE_SCOPE,
            "Image",
            "Next picture in the folder (animated: Space plays or pauses)",
            &["Right", "PgDn", "Space"],
        ),
        same(
            "media.image.first",
            IMAGE_SCOPE,
            "Image",
            "First picture in the folder",
            &["Home"],
        ),
        same(
            "media.image.last",
            IMAGE_SCOPE,
            "Image",
            "Last picture in the folder",
            &["End"],
        ),
        same(
            "media.image.anim-back",
            IMAGE_SCOPE,
            "Image",
            "Previous frame of an animated picture",
            &[","],
        ),
        same(
            "media.image.anim-forward",
            IMAGE_SCOPE,
            "Image",
            "Next frame of an animated picture",
            &["."],
        ),
        same(
            "media.image.zoom-in",
            IMAGE_SCOPE,
            "Image",
            "Zoom in",
            &["+", "="],
        ),
        same(
            "media.image.zoom-out",
            IMAGE_SCOPE,
            "Image",
            "Zoom out",
            &["-"],
        ),
        same(
            "media.image.fit",
            IMAGE_SCOPE,
            "Image",
            "Fit to the window",
            &["0"],
        ),
        same(
            "media.image.actual-size",
            IMAGE_SCOPE,
            "Image",
            "Actual size (100%)",
            &["1"],
        ),
        same("media.image.rotate", IMAGE_SCOPE, "Image", "Rotate", &["R"]),
        same("media.image.crop", IMAGE_SCOPE, "Image", "Crop", &["C"]),
        same("media.image.markup", IMAGE_SCOPE, "Image", "Markup", &["M"]),
        same(
            "media.image.info",
            IMAGE_SCOPE,
            "Image",
            "Show or hide the details",
            &["I"],
        ),
        same(
            "media.image.slideshow",
            IMAGE_SCOPE,
            "Image",
            "Start or stop the slideshow",
            &["S"],
        ),
        same(
            "media.image.apply",
            IMAGE_SCOPE,
            "Image",
            "Apply the crop, markup or resize you are making",
            &["Enter"],
        ),
        same(
            "media.image.copy",
            IMAGE_SCOPE,
            "Image",
            "Copy the picture",
            &["Ctrl+C"],
        ),
        same(
            "media.image.paste",
            IMAGE_SCOPE,
            "Image",
            "Paste a picture or text",
            &["Ctrl+V"],
        ),
        same(
            "media.image.save",
            IMAGE_SCOPE,
            "Image",
            "Save",
            &["Ctrl+S"],
        ),
        same(
            "media.image.save-as",
            IMAGE_SCOPE,
            "Image",
            "Save as",
            &["Ctrl+Shift+S"],
        ),
        same(
            "media.image.undo",
            IMAGE_SCOPE,
            "Image",
            "Undo",
            &["Ctrl+Z"],
        ),
        same(
            "media.image.redo",
            IMAGE_SCOPE,
            "Image",
            "Redo",
            &["Ctrl+Shift+Z", "Ctrl+Y"],
        ),
        same(
            "media.image.print",
            IMAGE_SCOPE,
            "Image",
            "Print",
            &["Ctrl+P"],
        ),
    ]
}

/// Markup tools, while markup is open with no text box (the letters are the tool keys).
fn markup_actions() -> Vec<ActionDef> {
    const GROUP: &str = "Markup and canvas tools";
    vec![
        same(
            "media.markup.delete",
            MARKUP_SCOPE,
            GROUP,
            "Delete the selected mark",
            &["Delete"],
        ),
        same("media.markup.select", MARKUP_SCOPE, GROUP, "Select", &["V"]),
        same("media.markup.hand", MARKUP_SCOPE, GROUP, "Hand", &["H"]),
        same("media.markup.pen", MARKUP_SCOPE, GROUP, "Pen", &["P"]),
        same(
            "media.markup.highlighter",
            MARKUP_SCOPE,
            GROUP,
            "Highlighter",
            &["Y"],
        ),
        same("media.markup.arrow", MARKUP_SCOPE, GROUP, "Arrow", &["A"]),
        same("media.markup.box", MARKUP_SCOPE, GROUP, "Box", &["R"]),
        same(
            "media.markup.ellipse",
            MARKUP_SCOPE,
            GROUP,
            "Ellipse",
            &["O"],
        ),
        same("media.markup.line", MARKUP_SCOPE, GROUP, "Line", &["L"]),
        same("media.markup.text", MARKUP_SCOPE, GROUP, "Text", &["T"]),
        same("media.markup.eraser", MARKUP_SCOPE, GROUP, "Eraser", &["E"]),
        same(
            "media.markup.eyedropper",
            MARKUP_SCOPE,
            GROUP,
            "Eyedropper",
            &["I"],
        ),
        same(
            "media.markup.bucket",
            MARKUP_SCOPE,
            GROUP,
            "Paint bucket",
            &["G"],
        ),
        same(
            "media.markup.fill",
            MARKUP_SCOPE,
            GROUP,
            "Fill shapes on or off",
            &["F"],
        ),
    ]
}

/// Audio and video (one player, one set of keys).
fn player_actions() -> Vec<ActionDef> {
    const GROUP: &str = "Audio and video";
    let p = |id: &str, label: &str, chords: &[&str]| {
        same(
            &format!("media.player.{id}"),
            PLAYER_SCOPE,
            GROUP,
            label,
            chords,
        )
    };
    vec![
        p("toggle-play", "Play or pause", &["Space", "K"]),
        p(
            "seek-back",
            "Back 5 seconds (Shift: 30 seconds)",
            &["Left", "Shift+Left"],
        ),
        p(
            "seek-forward",
            "Forward 5 seconds (Shift: 30 seconds)",
            &["Right", "Shift+Right"],
        ),
        p("volume-up", "Volume up", &["Up"]),
        p("volume-down", "Volume down", &["Down"]),
        p("slower", "Slower playback", &["[", "-"]),
        p("faster", "Faster playback", &["]", "+"]),
        p("normal-speed", "Normal speed", &["="]),
        p("mute", "Mute", &["M"]),
        p("subs-toggle", "Show or hide subtitles", &["V"]),
        p("subs-earlier", "Subtitles earlier", &["G"]),
        p("subs-later", "Subtitles later", &["H"]),
        p("subs-smaller", "Subtitle text smaller", &["Shift+G"]),
        p("subs-larger", "Subtitle text larger", &["Shift+H"]),
        p("info", "Show or hide the details", &["I"]),
        p("loop", "Loop", &["L"]),
        p("fullscreen", "Full screen", &["F"]),
        p("next", "Next file in the folder", &["N"]),
        p("previous", "Previous file in the folder", &["P"]),
        p("frame-back", "Previous frame (video)", &[","]),
        p("frame-forward", "Next frame (video)", &["."]),
        p("start", "Go to the start", &["Home"]),
    ]
}

/// The text tab: the editor's own keys, after Tab (which the text box inserts itself).
fn text_actions() -> Vec<ActionDef> {
    const GROUP: &str = "Text";
    vec![
        same("media.text.save", TEXT_SCOPE, GROUP, "Save", &["Ctrl+S"]),
        same(
            "media.text.save-as",
            TEXT_SCOPE,
            GROUP,
            "Save as",
            &["Ctrl+Shift+S"],
        ),
        same("media.text.find", TEXT_SCOPE, GROUP, "Find", &["Ctrl+F"]),
        same("media.text.undo", TEXT_SCOPE, GROUP, "Undo", &["Ctrl+Z"]),
        same(
            "media.text.redo",
            TEXT_SCOPE,
            GROUP,
            "Redo",
            &["Ctrl+Shift+Z", "Ctrl+Y"],
        ),
    ]
}

/// The files tab. Nothing happens while a dialog is open (its text fields take the keys).
fn files_actions() -> Vec<ActionDef> {
    const GROUP: &str = "Files";
    vec![
        same(
            "media.files.rename",
            FILES_SCOPE,
            GROUP,
            "Rename the selected file",
            &["F2"],
        ),
        same(
            "media.files.up",
            FILES_SCOPE,
            GROUP,
            "Select the row above",
            &["Up"],
        ),
        same(
            "media.files.down",
            FILES_SCOPE,
            GROUP,
            "Select the row below",
            &["Down"],
        ),
        same(
            "media.files.open",
            FILES_SCOPE,
            GROUP,
            "Open the selected item",
            &["Enter"],
        ),
        same(
            "media.files.parent",
            FILES_SCOPE,
            GROUP,
            "Up to the parent folder",
            &["Backspace"],
        ),
        same("media.files.copy", FILES_SCOPE, GROUP, "Copy", &["Ctrl+C"]),
        same("media.files.cut", FILES_SCOPE, GROUP, "Cut", &["Ctrl+X"]),
        same(
            "media.files.paste",
            FILES_SCOPE,
            GROUP,
            "Paste",
            &["Ctrl+V"],
        ),
        same(
            "media.files.undo",
            FILES_SCOPE,
            GROUP,
            "Undo the last file change",
            &["Ctrl+Z"],
        ),
    ]
}

/// The snip overlay. Its keys are answered in Rust (capture.slint forwards them).
fn capture_actions() -> Vec<ActionDef> {
    const GROUP: &str = "Snip";
    vec![
        same(
            "media.capture.cancel",
            CAPTURE_SCOPE,
            GROUP,
            "Cancel the snip",
            &["Escape"],
        ),
        same(
            "media.capture.confirm",
            CAPTURE_SCOPE,
            GROUP,
            "Snip the whole screen (in screen mode)",
            &["Enter"],
        ),
    ]
}

/// The OS-wide keys, registered with the operating system (hotkeys.rs).
fn system_actions() -> Vec<ActionDef> {
    const GROUP: &str = "Screenshots";
    vec![
        same(
            "media.system.snip-region",
            SYSTEM_SCOPE,
            GROUP,
            "Snip an area (or a window, or the whole screen)",
            &["Print Screen"],
        ),
        same(
            "media.system.snip-window",
            SYSTEM_SCOPE,
            GROUP,
            "Snip a window",
            &["Alt+Print Screen"],
        ),
        same(
            "media.system.snip-screen",
            SYSTEM_SCOPE,
            GROUP,
            "Save the whole screen at once",
            &["Ctrl+Print Screen"],
        ),
        same(
            "media.system.toggle-recording",
            SYSTEM_SCOPE,
            GROUP,
            "Start or stop a screen recording",
            &["Shift+Print Screen"],
        ),
    ]
}

/// The user's overrides file: `keybindings.json` in Media's app-data folder.
pub fn keybindings_file() -> PathBuf {
    crate::prefs::data_dir().join("keybindings.json")
}

/// The scopes the shortcut list shows on `page`: the window's keys and the OS-wide keys on every tab, then the tab's own.
/// The snip overlay's scope is left out: it is only active inside the overlay.
pub fn scopes_of_page(page: &str) -> Vec<&'static str> {
    let own: &[&'static str] = match page {
        "files" => &[FILES_SCOPE],
        "image" => &[IMAGE_SCOPE, MARKUP_SCOPE],
        "audio" | "video" => &[PLAYER_SCOPE],
        "text" => &[TEXT_SCOPE],
        _ => &[],
    };
    let mut scopes = vec![WINDOW_SCOPE, SYSTEM_SCOPE];
    scopes.extend_from_slice(own);
    scopes
}

/// The shortcut list's rows for `page`: the groups of its scopes, each action with the keys it has now (the user's
/// overrides on top).
pub fn shortcut_sections(page: &str) -> ModelRc<ShortcutSection> {
    let keymap = rimelight_keymap::current();
    let scopes = scopes_of_page(page);
    let section_of = |section: rimelight_keymap::DialogSection| ShortcutSection {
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
    model(
        keymap
            .dialog_sections(&scopes)
            .into_iter()
            .map(section_of)
            .collect(),
    )
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// Rebuilds the shortcut list for the focused page from the running keymap. Call it when that page changes, at startup, and
/// after the bindings change (the settings rebind screen calls it). Does nothing before the window exists.
pub fn refresh_shortcuts() {
    crate::app::with_app(|app| {
        let page = app.ui.global::<crate::ui::MediaShell>().get_page();
        app.ui
            .global::<crate::ui::ShortcutsCtl>()
            .set_sections(shortcut_sections(page.as_str()));
    });
}

/// Loads the user's overrides and makes the keymap Media's catalogue with them on top. Call once at startup, before any key
/// or hotkey is read. A broken overrides file is logged and the defaults stay.
pub fn load() {
    let mut keymap = Keymap::new(catalogue(), Platform::current());
    let path = keybindings_file();
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Err(err) = keymap.load_overrides(&text)
    {
        eprintln!("rimelight-media: {err}; using the default keys");
    }
    rimelight_keymap::set_current(keymap);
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
    fn every_action_is_media_s_own() {
        for def in catalogue() {
            assert!(
                def.id.starts_with("media."),
                "{} is not a media action",
                def.id
            );
            assert!(
                def.scope.starts_with("media."),
                "{} has scope {}",
                def.id,
                def.scope
            );
        }
    }

    #[test]
    fn the_new_media_scopes_and_redo_are_bound() {
        let keymap = Keymap::new(catalogue(), Platform::Other);
        let shift_z = Chord::parse("Ctrl+Shift+Z").unwrap();
        assert_eq!(
            keymap.lookup(&[IMAGE_SCOPE], &shift_z),
            Some("media.image.redo")
        );
        assert_eq!(
            keymap.lookup(&[FILES_SCOPE], &Chord::parse("Ctrl+C").unwrap()),
            Some("media.files.copy")
        );
        assert_eq!(
            keymap.lookup(&[CAPTURE_SCOPE], &Chord::parse("Escape").unwrap()),
            Some("media.capture.cancel")
        );
        assert_eq!(
            keymap.lookup(&[WINDOW_SCOPE], &Chord::parse("Ctrl+?").unwrap()),
            Some("media.show-shortcuts")
        );
    }
}
