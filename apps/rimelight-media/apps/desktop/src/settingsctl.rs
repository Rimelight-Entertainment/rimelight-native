//! Settings page: preferences, install and default apps, keys, folders, theme.

use std::rc::Rc;

use rimelight_keymap::{Keymap, KeymapError, Platform, SettingsRow, SettingsSection, press_chord};
use slint::{ComponentHandle as _, ModelRc, SharedString, VecModel};

use crate::app::{App, toast, with_app};
use crate::install;
use crate::ui;
use rimelight_ui_kit::toast::Tone;

/// Tells a help-menu form whether the browser opened its issue page (status 1), or not (status 2, with the reason).
fn report_opened(opened: bool, set: impl FnOnce(i32, &str)) {
    if opened {
        set(1, "");
    } else {
        set(2, "Check your default browser.");
    }
}

fn settings(app: &Rc<App>) -> ui::Settings<'_> {
    app.ui.global::<ui::Settings>()
}

pub fn wire(app: &Rc<App>) {
    // The help menu's forms: each submit opens a GitHub issue in the browser and reports whether it opened.
    let weak = app.ui.as_weak();
    app.ui.on_feedback_submitted(move |kind, message| {
        let Some(ui) = weak.upgrade() else { return };
        let title = rimelight_platform::issue_title(&format!("Feedback ({kind}): {message}"));
        let url = rimelight_platform::new_issue_url(&title, &message, "feedback");
        report_opened(rimelight_platform::open_uri(&url), |code, detail| {
            ui.set_feedback_status(code);
            ui.set_feedback_detail(detail.into());
        });
    });
    let weak = app.ui.as_weak();
    app.ui.on_report_submitted(move |title, description| {
        let Some(ui) = weak.upgrade() else { return };
        let url = rimelight_platform::new_issue_url(
            &rimelight_platform::issue_title(&title),
            &description,
            "bug",
        );
        report_opened(rimelight_platform::open_uri(&url), |code, detail| {
            ui.set_report_status(code);
            ui.set_report_detail(detail.into());
        });
    });
    // Quit ends the app completely (the tray does not keep it running).
    app.ui.on_quit_clicked(|| std::process::exit(0));
    app.ui.on_settings_opened(|| with_app(refresh));
    let s = settings(app);
    s.on_changed(|| with_app(save_from_ui));
    app.ui
        .global::<ui::BarState>()
        .on_theme_clicked(|| with_app(cycle_theme));
    s.on_check_updates(|| with_app(|a| crate::app::check_updates(a, true)));
    s.on_open_releases(|| {
        if let Some(url) = crate::releases_page() {
            rimelight_platform::open_uri(&url);
        }
    });
    s.on_open_link(|url| {
        rimelight_platform::open_uri(url.as_str());
    });
    s.on_register_defaults(|| {
        with_app(
            |a| match install::register_defaults(a.prefs.borrow().file_types) {
                Ok(()) => {
                    toast(
                        Tone::Success,
                        "File types registered",
                        "Now pick Rimelight Media in Windows' default apps.",
                    );
                    refresh(a);
                }
                Err(e) => toast(
                    Tone::Danger,
                    "Could not register the file types",
                    e.to_string(),
                ),
            },
        )
    });
    s.on_open_default_settings(install::open_default_apps_settings);
    s.on_keyboard_opened(|| with_app(|a| refresh_keyboard(a, "")));
    s.on_keyboard_search(|query| with_app(|a| refresh_keyboard(a, &query)));
    s.on_keyboard_binding_set(|id, key, control, alt, shift, meta, query| {
        with_app(|a| {
            let chord = press_chord(&key, control, alt, shift, meta, Platform::current());
            keyboard_change(a, &query, |keymap| keymap.set_binding(&id, vec![chord]));
        })
    });
    s.on_keyboard_reset(|id, query| {
        with_app(|a| {
            keyboard_change(a, &query, |keymap| {
                keymap.reset(&id);
                Ok(())
            });
        })
    });
    s.on_keyboard_reset_all(|query| {
        with_app(|a| {
            keyboard_change(a, &query, |keymap| {
                keymap.reset_all();
                Ok(())
            });
        })
    });
    s.on_pick_canvas_folder(|| {
        with_app(|a| {
            let current = a.prefs.borrow().canvas_dir.clone();
            if let Some(dir) = rfd::FileDialog::new().set_directory(current).pick_folder() {
                {
                    let mut p = a.prefs.borrow_mut();
                    p.canvas_dir = dir;
                    p.save();
                }
                refresh(a);
            }
        })
    });
    s.on_pick_folder(|screenshots| {
        with_app(move |a| {
            let current = if screenshots {
                a.prefs.borrow().screenshot_dir.clone()
            } else {
                a.prefs.borrow().recording_dir.clone()
            };
            if let Some(dir) = rfd::FileDialog::new().set_directory(current).pick_folder() {
                {
                    let mut p = a.prefs.borrow_mut();
                    if screenshots {
                        p.screenshot_dir = dir;
                    } else {
                        p.recording_dir = dir;
                    }
                    p.save();
                }
                refresh(a);
            }
        })
    });
    refresh(app);
    refresh_keyboard(app, "");
}

/// Fills the keyboard shortcuts list from the running keymap, keeping the rows that match `query` (the search text).
/// Called when Settings opens, and again after each change with the search text the list still shows.
pub fn refresh_keyboard(app: &Rc<App>, query: &str) {
    let keymap = rimelight_keymap::current();
    let sections: Vec<ui::KeyboardShortcutSection> = keymap
        .settings_sections(query)
        .into_iter()
        .map(section_ui)
        .collect();
    let s = settings(app);
    s.set_keyboard_sections(ModelRc::new(VecModel::from(sections)));
    s.set_keyboard_any_changed(keymap.any_overridden());
}

/// Applies one shortcut change: `change` runs on the keymap, the result is saved to `keybindings.json` and becomes the running
/// keymap. Then the OS-wide keys are registered again (they may have moved), the shortcut labels refresh, and the list is
/// rebuilt. A change that cannot be saved is reported, and the keymap stays as it was.
fn keyboard_change(
    app: &Rc<App>,
    query: &str,
    change: impl FnOnce(&mut Keymap) -> Result<(), KeymapError>,
) {
    if let Err(err) = rimelight_keymap::change_current(&crate::keymap::keybindings_file(), change) {
        toast(
            Tone::Danger,
            "Couldn't save keyboard shortcuts",
            err.to_string(),
        );
    }
    // start_hotkeys refreshes the page's other values, not the list, so the list is rebuilt after it (with the search text).
    crate::app::start_hotkeys(app);
    crate::keymap::refresh_shortcuts();
    refresh_keyboard(app, query);
}

fn section_ui(section: SettingsSection) -> ui::KeyboardShortcutSection {
    ui::KeyboardShortcutSection {
        title: section.title.into(),
        rows: ModelRc::new(VecModel::from(
            section.rows.into_iter().map(row_ui).collect::<Vec<_>>(),
        )),
    }
}

fn row_ui(row: SettingsRow) -> ui::KeyboardShortcutRow {
    let chords: Vec<ui::KeyboardShortcutChord> = row
        .chords
        .into_iter()
        .map(|keys| ui::KeyboardShortcutChord {
            keys: ModelRc::new(VecModel::from(
                keys.into_iter().map(SharedString::from).collect::<Vec<_>>(),
            )),
        })
        .collect();
    ui::KeyboardShortcutRow {
        id: row.id.into(),
        label: row.label.into(),
        chords: ModelRc::new(VecModel::from(chords)),
        is_default: row.is_default,
        conflict: row.conflict.into(),
    }
}

pub fn refresh(app: &Rc<App>) {
    let s = settings(app);
    let p = app.prefs.borrow();
    s.set_theme(p.theme);
    s.set_background(p.background);
    s.set_start_with_windows(start_with_windows_on());
    s.set_printscreen_ours(!install::windows_printscreen_on());
    s.set_snip_copy(p.snip_copy);
    s.set_snip_save(p.snip_save);
    s.set_snip_open(p.snip_open);
    s.set_rec_system_audio(p.rec_system_audio);
    s.set_rec_mic(p.rec_mic);
    s.set_rec_fps(p.rec_fps);
    s.set_screenshot_folder(p.screenshot_dir.display().to_string().into());
    s.set_recording_folder(p.recording_dir.display().to_string().into());
    s.set_canvas_folder(p.canvas_dir.display().to_string().into());
    drop(p);
    s.set_installed(rimelight_update::installed_version().is_some());
    let hk = app
        .hotkeys
        .borrow()
        .as_ref()
        .map(|h| h.status.clone())
        .unwrap_or_else(|| "The keys are off (they could not be registered).".into());
    s.set_hotkeys_status(hk.into());
    // The About dialog (packages/ui/rimelight_shell/ui/about.slint) shows the version; its credits are in ui/app.slint.
    s.set_version(env!("CARGO_PKG_VERSION").into());
}

/// Whether the start-with-Windows entry (the HKCU Run value that install.rs writes) exists.
#[cfg(windows)]
fn start_with_windows_on() -> bool {
    use winreg::enums::HKEY_CURRENT_USER;
    winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .and_then(|k| k.get_value::<String, _>(install::APP_NAME))
        .is_ok()
}

#[cfg(not(windows))]
fn start_with_windows_on() -> bool {
    false
}

fn save_from_ui(app: &Rc<App>) {
    let s = settings(app);
    let tray_changed = {
        let mut p = app.prefs.borrow_mut();
        let before = p.background;
        p.theme = s.get_theme();
        p.background = s.get_background();
        p.snip_copy = s.get_snip_copy();
        p.snip_save = s.get_snip_save();
        p.snip_open = s.get_snip_open();
        p.rec_system_audio = s.get_rec_system_audio();
        p.rec_mic = s.get_rec_mic();
        p.rec_fps = s.get_rec_fps();
        p.save();
        before != p.background
    };
    apply_theme(app);
    let ours = s.get_printscreen_ours();
    if ours == install::windows_printscreen_on() {
        install::set_windows_printscreen(!ours);
        {
            let mut p = app.prefs.borrow_mut();
            p.printscreen_changed = ours;
            p.save();
        }
        crate::app::start_hotkeys(app);
    }
    if tray_changed {
        let on = app.prefs.borrow().background;
        crate::capturectl::ensure_tray(app, on);
        toast(
            Tone::Info,
            if on {
                "Stays in the tray"
            } else {
                "Quits when closed"
            },
            if on {
                "Rimelight Media now stays in the tray when you close the window."
            } else {
                "Rimelight Media now quits when you close the window."
            },
        );
    }
    // Start with Windows is its own switch: it only changes the Run entry, not the tray.
    let start = s.get_start_with_windows();
    if start != start_with_windows_on() {
        install::set_run_at_login(start.then(install::launcher_path).as_deref());
    }
}

/// The status bar's theme button: system, then light, then dark, then system again. It sets the Settings page's theme and
/// runs its change handler, which saves the preference and applies it.
fn cycle_theme(app: &Rc<App>) {
    let next = match app.prefs.borrow().theme {
        2 => 0,
        0 => 1,
        _ => 2,
    };
    settings(app).set_theme(next);
    settings(app).invoke_changed();
}

pub fn apply_theme(app: &Rc<App>) {
    let theme = app.prefs.borrow().theme;
    let mode = match theme {
        0 => rimelight_ui_kit::theme::Mode::Light,
        1 => rimelight_ui_kit::theme::Mode::Dark,
        _ => rimelight_ui_kit::theme::Mode::System,
    };
    ui::theme::set_mode(&app.ui, mode);
    // The status bar's theme button shows the same mode.
    app.ui.global::<ui::BarState>().set_theme(theme);
    // The tray menu is a Windows menu: it follows the same choice (1 like Windows, 2 dark, 3 light).
    rimelight_platform::set_menu_theme(match app.prefs.borrow().theme {
        0 => 3,
        1 => 2,
        _ => 1,
    });
}
