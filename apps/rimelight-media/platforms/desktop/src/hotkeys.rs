//! Global keys: Print Screen (snip an area), Alt+Print Screen (snip a window), Ctrl+Print Screen (whole screen at once),
//! Shift+Print Screen (start or stop a screen recording). The chords come from the keymap's `media.system.*` actions, so a user's
//! override in `keybindings.json` (in the app's data folder) moves them. Every chord of those actions is registered with the
//! OS; one that cannot be mapped to a key, or that the OS refuses, is named in the status line. Polled from a Slint timer, as
//! rimelight-space does for its pop-out key.

use std::time::Duration;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use rimelight_keymap::{Chord, Platform, Style};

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
    ("media.system.snip-region", Action::SnipRegion),
    ("media.system.snip-window", Action::SnipWindow),
    ("media.system.snip-screen", Action::SnipScreen),
    ("media.system.toggle-recording", Action::ToggleRecording),
];

/// The key codes of the letters A to Z, in order.
const LETTERS: [Code; 26] = [
    Code::KeyA,
    Code::KeyB,
    Code::KeyC,
    Code::KeyD,
    Code::KeyE,
    Code::KeyF,
    Code::KeyG,
    Code::KeyH,
    Code::KeyI,
    Code::KeyJ,
    Code::KeyK,
    Code::KeyL,
    Code::KeyM,
    Code::KeyN,
    Code::KeyO,
    Code::KeyP,
    Code::KeyQ,
    Code::KeyR,
    Code::KeyS,
    Code::KeyT,
    Code::KeyU,
    Code::KeyV,
    Code::KeyW,
    Code::KeyX,
    Code::KeyY,
    Code::KeyZ,
];

/// The key codes of the digits 0 to 9, in order.
const DIGITS: [Code; 10] = [
    Code::Digit0,
    Code::Digit1,
    Code::Digit2,
    Code::Digit3,
    Code::Digit4,
    Code::Digit5,
    Code::Digit6,
    Code::Digit7,
    Code::Digit8,
    Code::Digit9,
];

/// The key codes of F1 to F24, in order.
const F_KEYS: [Code; 24] = [
    Code::F1,
    Code::F2,
    Code::F3,
    Code::F4,
    Code::F5,
    Code::F6,
    Code::F7,
    Code::F8,
    Code::F9,
    Code::F10,
    Code::F11,
    Code::F12,
    Code::F13,
    Code::F14,
    Code::F15,
    Code::F16,
    Code::F17,
    Code::F18,
    Code::F19,
    Code::F20,
    Code::F21,
    Code::F22,
    Code::F23,
    Code::F24,
];

/// The global-hotkey key code of a chord's key, named the way `rimelight_keymap` names keys (`Up`, `PgDn`, `Print Screen`,
/// `F11`, a letter as its capital, `+` and `?` as the US keys they sit on). None when the key has no code here.
pub fn code_of(key: &str) -> Option<Code> {
    let mut chars = key.chars();
    if let (Some(only), None) = (chars.next(), chars.next()) {
        return match only {
            'A'..='Z' | 'a'..='z' => {
                Some(LETTERS[(only.to_ascii_uppercase() as u8 - b'A') as usize])
            }
            '0'..='9' => Some(DIGITS[(only as u8 - b'0') as usize]),
            '`' => Some(Code::Backquote),
            '-' => Some(Code::Minus),
            '=' | '+' => Some(Code::Equal),
            '[' => Some(Code::BracketLeft),
            ']' => Some(Code::BracketRight),
            '\\' => Some(Code::Backslash),
            ';' => Some(Code::Semicolon),
            '\'' => Some(Code::Quote),
            ',' => Some(Code::Comma),
            '.' => Some(Code::Period),
            '/' | '?' => Some(Code::Slash),
            ' ' => Some(Code::Space),
            _ => None,
        };
    }
    match key {
        "Up" => Some(Code::ArrowUp),
        "Down" => Some(Code::ArrowDown),
        "Left" => Some(Code::ArrowLeft),
        "Right" => Some(Code::ArrowRight),
        "Home" => Some(Code::Home),
        "End" => Some(Code::End),
        "PgUp" => Some(Code::PageUp),
        "PgDn" => Some(Code::PageDown),
        "Insert" => Some(Code::Insert),
        "Delete" => Some(Code::Delete),
        "Space" => Some(Code::Space),
        "Enter" => Some(Code::Enter),
        "Tab" => Some(Code::Tab),
        "Escape" => Some(Code::Escape),
        "Backspace" => Some(Code::Backspace),
        "Print Screen" => Some(Code::PrintScreen),
        _ => {
            let digits = key.strip_prefix('F')?;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let number: usize = digits.parse().ok()?;
            F_KEYS.get(number.checked_sub(1)?).copied()
        }
    }
}

/// The modifiers of a chord for the OS: the primary modifier is Cmd on macOS and Ctrl elsewhere. None when the chord has
/// no modifier (a bare key).
fn modifiers_of(chord: &Chord, platform: Platform) -> Option<Modifiers> {
    let mut mods = Modifiers::empty();
    if chord.mods.ctrl {
        mods |= match platform {
            Platform::Mac => Modifiers::SUPER,
            Platform::Other => Modifiers::CONTROL,
        };
    }
    if chord.mods.alt {
        mods |= Modifiers::ALT;
    }
    if chord.mods.shift {
        mods |= Modifiers::SHIFT;
    }
    (!mods.is_empty()).then_some(mods)
}

/// The global hotkey for a chord: its modifiers and key code. Err says why the chord cannot be a global key.
fn hotkey_of(chord: &Chord, platform: Platform) -> Result<HotKey, String> {
    let code = code_of(&chord.key)
        .ok_or_else(|| format!("the key {} has no global key code", chord.key))?;
    Ok(HotKey::new(modifiers_of(chord, platform), code))
}

pub fn start(on_action: impl Fn(Action) + 'static) -> Option<Hotkeys> {
    crate::keymap::load();
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("rimelight-media: global keys are off: {e}");
            return None;
        }
    };
    let keymap = rimelight_keymap::current();
    let platform = keymap.platform();
    let mut registered = Vec::new();
    let mut failed = Vec::new();
    let mut refused = false;
    for (id, action) in SYSTEM_KEYS {
        let label = keymap
            .action(id)
            .map(|def| def.label.clone())
            .unwrap_or_else(|| id.to_string());
        for chord in keymap.bindings(id) {
            let text = chord.display(platform, Style::Text);
            let hotkey = match hotkey_of(&chord, platform) {
                Ok(hotkey) => hotkey,
                Err(reason) => {
                    failed.push(format!("{label} ({text}): {reason}"));
                    continue;
                }
            };
            match manager.register(hotkey) {
                Ok(()) => registered.push((hotkey.id(), action)),
                Err(e) => {
                    refused = true;
                    failed.push(format!("{label} ({text}): the system refused it ({e})"));
                }
            }
        }
    }
    let status = if failed.is_empty() {
        "All keys are active.".to_string()
    } else {
        let hint = if refused {
            " Another app, another Rimelight Media window, or Windows' own \"Use the Print screen key to open screen capture\" setting may be using them."
        } else {
            ""
        };
        format!("Not active: {}.{hint}", failed.join("; "))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(text: &str) -> Chord {
        Chord::parse(text).unwrap_or_else(|| panic!("{text} does not parse"))
    }

    #[test]
    fn letters_digits_and_f_keys_map_to_their_codes() {
        assert_eq!(code_of("A"), Some(Code::KeyA));
        assert_eq!(code_of("Z"), Some(Code::KeyZ));
        assert_eq!(code_of("M"), Some(Code::KeyM));
        assert_eq!(code_of("0"), Some(Code::Digit0));
        assert_eq!(code_of("9"), Some(Code::Digit9));
        assert_eq!(code_of("F1"), Some(Code::F1));
        assert_eq!(code_of("F12"), Some(Code::F12));
        assert_eq!(code_of("F24"), Some(Code::F24));
        assert_eq!(code_of("F25"), None);
        assert_eq!(code_of("F0"), None);
        assert_eq!(code_of("F+1"), None);
    }

    #[test]
    fn named_keys_map_to_their_codes() {
        assert_eq!(code_of("Up"), Some(Code::ArrowUp));
        assert_eq!(code_of("Down"), Some(Code::ArrowDown));
        assert_eq!(code_of("Left"), Some(Code::ArrowLeft));
        assert_eq!(code_of("Right"), Some(Code::ArrowRight));
        assert_eq!(code_of("Home"), Some(Code::Home));
        assert_eq!(code_of("End"), Some(Code::End));
        assert_eq!(code_of("PgUp"), Some(Code::PageUp));
        assert_eq!(code_of("PgDn"), Some(Code::PageDown));
        assert_eq!(code_of("Insert"), Some(Code::Insert));
        assert_eq!(code_of("Delete"), Some(Code::Delete));
        assert_eq!(code_of("Space"), Some(Code::Space));
        assert_eq!(code_of("Enter"), Some(Code::Enter));
        assert_eq!(code_of("Tab"), Some(Code::Tab));
        assert_eq!(code_of("Escape"), Some(Code::Escape));
        assert_eq!(code_of("Backspace"), Some(Code::Backspace));
        assert_eq!(code_of("Print Screen"), Some(Code::PrintScreen));
    }

    #[test]
    fn punctuation_maps_to_the_key_it_sits_on() {
        assert_eq!(code_of("`"), Some(Code::Backquote));
        assert_eq!(code_of("-"), Some(Code::Minus));
        assert_eq!(code_of("="), Some(Code::Equal));
        assert_eq!(code_of("+"), Some(Code::Equal));
        assert_eq!(code_of("["), Some(Code::BracketLeft));
        assert_eq!(code_of("]"), Some(Code::BracketRight));
        assert_eq!(code_of("\\"), Some(Code::Backslash));
        assert_eq!(code_of(";"), Some(Code::Semicolon));
        assert_eq!(code_of("'"), Some(Code::Quote));
        assert_eq!(code_of(","), Some(Code::Comma));
        assert_eq!(code_of("."), Some(Code::Period));
        assert_eq!(code_of("/"), Some(Code::Slash));
        assert_eq!(code_of("?"), Some(Code::Slash));
    }

    #[test]
    fn keys_without_a_code_are_refused() {
        assert_eq!(code_of("Pause"), None);
        assert_eq!(code_of("Ctrl"), None);
        assert_eq!(code_of("é"), None);
        assert_eq!(code_of(""), None);
    }

    #[test]
    fn primary_modifier_is_cmd_on_mac_and_ctrl_elsewhere() {
        let chord = chord("Ctrl+Print Screen");
        assert_eq!(
            modifiers_of(&chord, Platform::Other),
            Some(Modifiers::CONTROL)
        );
        assert_eq!(modifiers_of(&chord, Platform::Mac), Some(Modifiers::SUPER));
    }

    #[test]
    fn alt_and_shift_map_on_both_platforms() {
        let all_mods = chord("Ctrl+Alt+Shift+K");
        let all = Modifiers::ALT | Modifiers::SHIFT;
        assert_eq!(
            modifiers_of(&all_mods, Platform::Other),
            Some(all | Modifiers::CONTROL)
        );
        assert_eq!(
            modifiers_of(&chord(" Alt+Left"), Platform::Mac),
            Some(Modifiers::ALT)
        );
        assert_eq!(
            modifiers_of(&chord("Shift+Tab"), Platform::Other),
            Some(Modifiers::SHIFT)
        );
        assert_eq!(modifiers_of(&chord("F5"), Platform::Other), None);
    }

    #[test]
    fn hotkey_of_combines_modifiers_and_code() {
        let hotkey = hotkey_of(&chord("Shift+Print Screen"), Platform::Other).unwrap();
        assert_eq!(hotkey.mods, Modifiers::SHIFT);
        assert_eq!(hotkey.key, Code::PrintScreen);
        let bare = hotkey_of(&chord("F11"), Platform::Other).unwrap();
        assert_eq!(bare.mods, Modifiers::empty());
        assert_eq!(bare.key, Code::F11);
    }

    #[test]
    fn hotkey_of_names_a_chord_it_cannot_map() {
        let Err(err) = hotkey_of(&chord("Ctrl+Pause"), Platform::Other) else {
            panic!("Ctrl+Pause should not map");
        };
        assert!(err.contains("Pause"), "{err}");
    }

    #[test]
    fn every_default_system_chord_maps() {
        let actions = crate::keymap::catalogue();
        for def in actions
            .iter()
            .filter(|def| def.scope == crate::keymap::SYSTEM_SCOPE)
        {
            for text in def.windows.iter().chain(def.mac.iter()) {
                for platform in [Platform::Other, Platform::Mac] {
                    assert!(
                        hotkey_of(&chord(text), platform).is_ok(),
                        "{} default {text} cannot be registered",
                        def.id
                    );
                }
            }
        }
    }
}
