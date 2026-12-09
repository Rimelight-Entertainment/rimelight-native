//! Global keys: Print Screen (snip an area), Alt+Print Screen (snip a window), Ctrl+Print Screen (whole screen at once),
//! Shift+Print Screen (start or stop a screen recording). The chords come from the keymap's `system.*` actions, so a user's
//! override in `keybindings.json` (in the app's data folder) moves them. Polled from a Slint timer, as rimelight-space
//! does for its pop-out key.

use std::path::PathBuf;
use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use rimelight_keymap::{Chord, Keymap, Platform};

#[derive(Clone, Copy, Debug)]
pub enum Action {
    SnipRegion,
    SnipWindow,
    SnipScreen,
    ToggleRecording,
}

pub struct Hotkeys {
    _manager: GlobalHotKeyManager,
    _timer: slint::Timer,
    pub status: String,
}

/// The OS-wide keymap actions and the action each one runs.
const SYSTEM_KEYS: [(&str, Action); 4] = [
    ("system.snip-region", Action::SnipRegion),
    ("system.snip-window", Action::SnipWindow),
    ("system.snip-screen", Action::SnipScreen),
    ("system.toggle-recording", Action::ToggleRecording),
];

/// The user's keyboard overrides, in the app's data folder. A missing or broken file means the defaults.
fn keymap_file() -> PathBuf {
    crate::prefs::data_dir().join("keybindings.json")
}

/// Makes the running keymap the defaults with the user's overrides on top. Call once at startup, before [`start`].
pub fn load_keymap() {
    let mut keymap = Keymap::new(Platform::current());
    if let Ok(text) = std::fs::read_to_string(keymap_file())
        && let Err(err) = keymap.load_overrides(&text)
    {
        // The overrides are left out; the defaults stay.
        eprintln!("rimelight-media: {err}; using the default keys");
    }
    rimelight_keymap::set_current(keymap);
}

/// The global hotkey for a chord, when it is one this app registers (the Print Screen keys).
fn hotkey_of(chord: &Chord) -> Option<HotKey> {
    let code = match chord.key.as_str() {
        "Print Screen" => Code::PrintScreen,
        _ => return None,
    };
    let mut mods = Modifiers::empty();
    if chord.mods.ctrl {
        mods |= Modifiers::CONTROL;
    }
    if chord.mods.alt {
        mods |= Modifiers::ALT;
    }
    if chord.mods.shift {
        mods |= Modifiers::SHIFT;
    }
    Some(HotKey::new((!mods.is_empty()).then_some(mods), code))
}

pub fn start(on_action: impl Fn(Action) + 'static) -> Option<Hotkeys> {
    load_keymap();
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("rimelight-media: global keys are off: {e}");
            return None;
        }
    };
    let keymap = rimelight_keymap::current();
    let mut registered = Vec::new();
    let mut failed = Vec::new();
    for (id, action) in SYSTEM_KEYS {
        let hotkey = keymap.bindings(id).first().and_then(hotkey_of);
        let Some(hotkey) = hotkey else {
            continue;
        };
        match manager.register(hotkey) {
            Ok(()) => registered.push((hotkey.id(), action)),
            Err(_) => failed.push(keymap.text(id)),
        }
    }
    let status = if failed.is_empty() {
        "All keys are active.".to_string()
    } else {
        format!(
            "Not available: {}. Another app (or another Rimelight Media window, or Windows' own \"Use the Print screen key to open screen capture\" setting) is using them.",
            failed.join(", ")
        )
    };
    // Win+Shift+S: the low-level hook swallows it, and Windows' own snipping overlay (if it starts anyway) is caught by a
    // window-event hook. Both set the flag that is read here.
    rimelight_platform::start_win_shift_s_hook();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(50),
        move || {
            if rimelight_platform::take_win_shift_s() {
                on_action(Action::SnipRegion);
            }
            while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
                if event.state != HotKeyState::Pressed {
                    continue;
                }
                if let Some((_, action)) = registered.iter().find(|(id, _)| *id == event.id) {
                    on_action(*action);
                }
            }
        },
    );
    Some(Hotkeys {
        _manager: manager,
        _timer: timer,
        status,
    })
}
