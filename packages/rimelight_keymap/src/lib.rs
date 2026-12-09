//! Rimelight keyboard shortcuts, in one place: the action catalogue ([`ACTIONS`]), chords (a key with its modifiers),
//! matching a key press to an action in the active scopes, display text for the shortcuts dialog and menus, user
//! overrides saved as JSON, and conflict checks within a scope. Plain Rust, no window, so its tests run alone.
//!
//! Chords are written as text: `"Ctrl+Alt+Shift+D"`, `"Alt+Left"`, `"Print Screen"`, `"Ctrl++"`. In a default, `Ctrl` is the
//! app's primary modifier: Ctrl on Windows and Linux, Cmd on macOS. Matching treats Ctrl and Cmd alike (`control || meta`,
//! as the editor always did), and the display names the key the platform uses.
//!
//! Scopes name where a shortcut applies: `global` (the app's window), `editor` (the block editor, while it has focus) and
//! `system` (the OS-wide Print Screen keys). [`Keymap::lookup`] takes the scopes that are active, in priority order.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::RwLock;

pub mod actions;

pub use actions::ACTIONS;

/// The platform the labels and defaults are read for. Windows and Linux share the `Other` layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Other,
}

impl Platform {
    /// The platform this build runs on.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

/// How a chord is written for people: words (`Ctrl+Shift+D`, `Cmd+Option+D`) or, on macOS, symbols (`⌘⌥D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Text,
    Symbols,
}

/// The modifier keys of a chord. `ctrl` is Ctrl or Cmd (the primary modifier).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// One key with its modifiers. The key is canonical: a single letter is upper case (`D`), and the named keys use the
/// names in [`canonical_key`] (`Up`, `Enter`, `Print Screen`, `F11`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: Mods,
    pub key: String,
}

impl Chord {
    /// A chord from modifiers and a key name. The key is canonicalised.
    pub fn new(mods: Mods, key: &str) -> Self {
        Self {
            mods,
            key: canonical_key(key),
        }
    }

    /// The chord of a key press. `ctrl` is `control || meta` (the primary modifier), `key` is the key's name or the
    /// character typed. A letter matches in either case.
    pub fn from_press(key: &str, ctrl: bool, alt: bool, shift: bool) -> Self {
        Self::new(Mods { ctrl, alt, shift }, key)
    }

    /// Reads a chord from text such as `Ctrl+Shift+D` or `Alt+Print Screen`. Modifier names are case-insensitive, and
    /// `Cmd` and `Option` are accepted for `Ctrl` and `Alt`. Returns None when no key follows the modifiers.
    pub fn parse(text: &str) -> Option<Self> {
        const PREFIXES: [(&str, Slot); 5] = [
            ("ctrl+", Slot::Ctrl),
            ("cmd+", Slot::Ctrl),
            ("alt+", Slot::Alt),
            ("option+", Slot::Alt),
            ("shift+", Slot::Shift),
        ];
        let mut mods = Mods::default();
        let mut rest = text.trim();
        'modifiers: loop {
            for (prefix, slot) in PREFIXES {
                let is_prefix = rest.len() > prefix.len()
                    && rest
                        .get(..prefix.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
                if is_prefix {
                    match slot {
                        Slot::Ctrl => mods.ctrl = true,
                        Slot::Alt => mods.alt = true,
                        Slot::Shift => mods.shift = true,
                    }
                    rest = &rest[prefix.len()..];
                    continue 'modifiers;
                }
            }
            break;
        }
        // A modifier with no key after it (`Ctrl+`) is not a chord. A lone `+` is a key (`Ctrl++`).
        let dangling = PREFIXES
            .iter()
            .any(|(prefix, _)| rest.eq_ignore_ascii_case(prefix));
        if rest.is_empty() || dangling {
            return None;
        }
        Some(Self::new(mods, rest))
    }

    /// The chord as its saved text: modifiers in the order Ctrl, Alt, Shift, then the key. [`Chord::parse`] reads it back.
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        if self.mods.ctrl {
            out.push_str("Ctrl+");
        }
        if self.mods.alt {
            out.push_str("Alt+");
        }
        if self.mods.shift {
            out.push_str("Shift+");
        }
        out.push_str(&self.key);
        out
    }

    /// The chord as shown to people on `platform`: `Ctrl+Shift+D` on Windows, `Cmd+Shift+D` on macOS, or `⌘⇧D` on macOS
    /// with [`Style::Symbols`]. Symbols are used on macOS only; other platforms always get the words.
    pub fn display(&self, platform: Platform, style: Style) -> String {
        match (style, platform) {
            (Style::Symbols, Platform::Mac) => {
                let mut out = String::new();
                if self.mods.ctrl {
                    out.push('⌘');
                }
                if self.mods.alt {
                    out.push('⌥');
                }
                if self.mods.shift {
                    out.push('⇧');
                }
                out.push_str(key_symbol(&self.key).unwrap_or(self.key.as_str()));
                out
            }
            _ => self.chips(platform, Style::Text).join("+"),
        }
    }

    /// The parts of the chord as separate keycaps, for the key chips in the shortcuts dialog:
    /// `["Ctrl", "Shift", "D"]`. With [`Style::Symbols`] on macOS the modifiers are symbols and the key is one cap.
    pub fn chips(&self, platform: Platform, style: Style) -> Vec<String> {
        let mut caps = Vec::new();
        if self.mods.ctrl {
            caps.push(
                match platform {
                    Platform::Mac => "Cmd",
                    Platform::Other => "Ctrl",
                }
                .to_string(),
            );
        }
        if self.mods.alt {
            caps.push(
                match platform {
                    Platform::Mac => "Option",
                    Platform::Other => "Alt",
                }
                .to_string(),
            );
        }
        if self.mods.shift {
            caps.push("Shift".to_string());
        }
        caps.push(match (style, platform) {
            (Style::Symbols, Platform::Mac) => key_symbol(&self.key)
                .map(str::to_string)
                .unwrap_or_else(|| key_word(&self.key)),
            _ => key_word(&self.key),
        });
        caps
    }
}

#[derive(Clone, Copy)]
enum Slot {
    Ctrl,
    Alt,
    Shift,
}

/// The canonical name of a key: a single character upper-cased, a known name in its usual spelling (`pgup` is `PgUp`,
/// `esc` is `Escape`, `f11` is `F11`), anything else as it was written.
pub fn canonical_key(key: &str) -> String {
    let mut chars = key.chars();
    if let (Some(only), None) = (chars.next(), chars.next()) {
        return only.to_uppercase().collect();
    }
    const NAMES: [&str; 16] = [
        "Up",
        "Down",
        "Left",
        "Right",
        "Enter",
        "Backspace",
        "Delete",
        "Tab",
        "Escape",
        "Home",
        "End",
        "Space",
        "PgUp",
        "PgDn",
        "Insert",
        "Print Screen",
    ];
    if let Some(name) = NAMES.iter().find(|name| name.eq_ignore_ascii_case(key)) {
        return (*name).to_string();
    }
    match key.to_ascii_lowercase().as_str() {
        "esc" => return "Escape".to_string(),
        "return" => return "Enter".to_string(),
        "pageup" => return "PgUp".to_string(),
        "pagedown" | "pgdown" => return "PgDn".to_string(),
        "printscreen" | "prtsc" => return "Print Screen".to_string(),
        _ => {}
    }
    if let Some(number) = key
        .strip_prefix(['F', 'f'])
        .filter(|digits| !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
    {
        return format!("F{number}");
    }
    key.to_string()
}

/// The key's word for people: `Esc` for Escape, the key itself otherwise.
fn key_word(key: &str) -> String {
    if key == "Escape" {
        "Esc".to_string()
    } else {
        key.to_string()
    }
}

/// The macOS symbol of a named key, if it has one.
fn key_symbol(key: &str) -> Option<&'static str> {
    Some(match key {
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        "Enter" => "↩",
        "Backspace" => "⌫",
        "Delete" => "⌦",
        "Tab" => "⇥",
        "Escape" => "⎋",
        _ => return None,
    })
}

/// One action of the catalogue. `scope` says where it applies, `group` is its heading in the shortcuts dialog, and
/// `windows` and `mac` are its default chords on each platform (an empty list means no key).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionDef {
    pub id: &'static str,
    pub scope: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub windows: &'static [&'static str],
    pub mac: &'static [&'static str],
}

/// The default chords of `def` on `platform`, parsed. Text that does not parse is dropped (the catalogue test checks none).
fn default_chords(def: &ActionDef, platform: Platform) -> Vec<Chord> {
    let texts = match platform {
        Platform::Mac => def.mac,
        Platform::Other => def.windows,
    };
    texts.iter().filter_map(|text| Chord::parse(text)).collect()
}

/// Why a keymap change or a saved file was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeymapError {
    /// No action has this id.
    UnknownAction(String),
    /// The saved overrides are not a JSON object of arrays of chord text.
    Json(String),
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownAction(id) => write!(f, "no shortcut action named {id}"),
            Self::Json(detail) => write!(f, "keyboard shortcut settings are not valid: {detail}"),
        }
    }
}

impl std::error::Error for KeymapError {}

/// The bindings of the catalogue for one platform, with the user's overrides on top.
#[derive(Clone, Debug)]
pub struct Keymap {
    platform: Platform,
    actions: &'static [ActionDef],
    /// Overrides by action id. An empty list means the action is unbound. Only chords that differ from the default are kept.
    overrides: BTreeMap<String, Vec<Chord>>,
}

/// Two or more actions in one scope bound to the same chord.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub scope: &'static str,
    pub chord: Chord,
    pub actions: Vec<&'static str>,
}

/// One row of the shortcuts dialog: the action, and each of its chords as key caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogRow {
    pub id: &'static str,
    pub label: &'static str,
    /// One entry per chord, the keys of each as caps. Empty when the action has no key.
    pub bindings: Vec<Vec<String>>,
}

/// A heading of the shortcuts dialog and its rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogSection {
    pub title: &'static str,
    pub rows: Vec<DialogRow>,
}

impl Keymap {
    /// The catalogue's defaults for `platform`, with no overrides.
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            actions: ACTIONS,
            overrides: BTreeMap::new(),
        }
    }

    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Every action of the catalogue, in catalogue order.
    pub fn actions(&self) -> &'static [ActionDef] {
        self.actions
    }

    /// The action with this id.
    pub fn action(&self, id: &str) -> Option<&'static ActionDef> {
        self.actions.iter().find(|def| def.id == id)
    }

    /// The chords an action is bound to now: the override if there is one, else the default for the platform.
    pub fn bindings(&self, id: &str) -> Vec<Chord> {
        match self.overrides.get(id) {
            Some(chords) => chords.clone(),
            None => self
                .action(id)
                .map(|def| default_chords(def, self.platform))
                .unwrap_or_default(),
        }
    }

    /// Whether the user has changed this action's keys.
    pub fn is_overridden(&self, id: &str) -> bool {
        self.overrides.contains_key(id)
    }

    /// Binds an action to `chords` (an empty list unbinds it). Chords equal to the default drop the override.
    pub fn set_binding(&mut self, id: &str, chords: Vec<Chord>) -> Result<(), KeymapError> {
        let def = self
            .action(id)
            .ok_or_else(|| KeymapError::UnknownAction(id.to_string()))?;
        if chords == default_chords(def, self.platform) {
            self.overrides.remove(id);
        } else {
            self.overrides.insert(id.to_string(), chords);
        }
        Ok(())
    }

    /// Puts one action back to its default keys.
    pub fn reset(&mut self, id: &str) {
        self.overrides.remove(id);
    }

    /// Puts every action back to its default keys.
    pub fn reset_all(&mut self) {
        self.overrides.clear();
    }

    /// The action a key press runs, looking in `scopes` in the order given. Within a scope, catalogue order decides.
    pub fn lookup(&self, scopes: &[&str], chord: &Chord) -> Option<&'static str> {
        for scope in scopes {
            for def in self.actions.iter().filter(|def| def.scope == *scope) {
                if self.bindings(def.id).contains(chord) {
                    return Some(def.id);
                }
            }
        }
        None
    }

    /// The other actions in `id`'s scope that already use `chord`. Empty when rebinding `id` to it is free.
    pub fn conflicts_with(&self, id: &str, chord: &Chord) -> Vec<&'static str> {
        let Some(scope) = self.action(id).map(|def| def.scope) else {
            return Vec::new();
        };
        self.actions
            .iter()
            .filter(|def| def.scope == scope && def.id != id)
            .filter(|def| self.bindings(def.id).contains(chord))
            .map(|def| def.id)
            .collect()
    }

    /// Every chord that two or more actions of one scope use now.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut seen: Vec<(&'static str, Chord, Vec<&'static str>)> = Vec::new();
        for def in self.actions {
            for chord in self.bindings(def.id) {
                let found = seen
                    .iter()
                    .position(|(scope, known, _)| *scope == def.scope && *known == chord);
                match found {
                    Some(index) => {
                        let ids = &mut seen[index].2;
                        if !ids.contains(&def.id) {
                            ids.push(def.id);
                        }
                    }
                    None => seen.push((def.scope, chord, vec![def.id])),
                }
            }
        }
        seen.into_iter()
            .filter(|(_, _, ids)| ids.len() > 1)
            .map(|(scope, chord, actions)| Conflict {
                scope,
                chord,
                actions,
            })
            .collect()
    }

    /// The first chord of an action as words (`Ctrl+Shift+D`), or an empty string when it has no key. Menus show this.
    pub fn text(&self, id: &str) -> String {
        self.bindings(id)
            .first()
            .map(|chord| chord.display(self.platform, Style::Text))
            .unwrap_or_default()
    }

    /// The shortcuts dialog's sections for `scopes`: one section per group, in the order the scopes and the catalogue
    /// give. A group that two scopes share is one section.
    pub fn dialog_sections(&self, scopes: &[&str]) -> Vec<DialogSection> {
        let mut sections: Vec<DialogSection> = Vec::new();
        for scope in scopes {
            for def in self.actions.iter().filter(|def| def.scope == *scope) {
                let row = DialogRow {
                    id: def.id,
                    label: def.label,
                    bindings: self
                        .bindings(def.id)
                        .iter()
                        .map(|chord| chord.chips(self.platform, Style::Symbols))
                        .collect(),
                };
                let found = sections
                    .iter()
                    .position(|section| section.title == def.group);
                match found {
                    Some(index) => sections[index].rows.push(row),
                    None => sections.push(DialogSection {
                        title: def.group,
                        rows: vec![row],
                    }),
                }
            }
        }
        sections
    }

    /// The user's overrides as JSON: an object from action id to its chords as text. Defaults are not written.
    pub fn overrides_json(&self) -> String {
        let object: serde_json::Map<String, serde_json::Value> = self
            .overrides
            .iter()
            .map(|(id, chords)| {
                let texts = chords
                    .iter()
                    .map(|chord| serde_json::Value::String(chord.canonical()))
                    .collect();
                (id.clone(), serde_json::Value::Array(texts))
            })
            .collect();
        serde_json::to_string_pretty(&serde_json::Value::Object(object)).unwrap_or_default()
    }

    /// Replaces the overrides with the ones in `text` (the output of [`Keymap::overrides_json`]). Ids the catalogue does
    /// not have are dropped, and so are chords that do not parse. A file that is not such an object is an error.
    pub fn load_overrides(&mut self, text: &str) -> Result<(), KeymapError> {
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|err| KeymapError::Json(err.to_string()))?;
        let serde_json::Value::Object(object) = value else {
            return Err(KeymapError::Json("expected a JSON object".to_string()));
        };
        let mut next = BTreeMap::new();
        for (id, list) in object {
            let Some(def) = self.action(&id) else {
                continue;
            };
            let serde_json::Value::Array(items) = list else {
                continue;
            };
            let chords: Vec<Chord> = items
                .iter()
                .filter_map(|item| item.as_str())
                .filter_map(Chord::parse)
                .collect();
            if chords != default_chords(def, self.platform) {
                next.insert(id, chords);
            }
        }
        self.overrides = next;
        Ok(())
    }
}

/// The keymap the running app uses. Starts as the defaults for this platform; an app replaces it with [`set_current`]
/// once it has loaded the user's overrides.
static CURRENT: RwLock<Option<Keymap>> = RwLock::new(None);

/// A copy of the keymap the running app uses.
pub fn current() -> Keymap {
    CURRENT
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(|| Keymap::new(Platform::current()))
}

/// Makes `keymap` the one the running app uses (after the user's overrides load, or after a change).
pub fn set_current(keymap: Keymap) {
    if let Ok(mut guard) = CURRENT.write() {
        *guard = Some(keymap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win() -> Keymap {
        Keymap::new(Platform::Other)
    }

    fn mac() -> Keymap {
        Keymap::new(Platform::Mac)
    }

    fn press(key: &str, ctrl: bool, alt: bool, shift: bool) -> Chord {
        Chord::from_press(key, ctrl, alt, shift)
    }

    #[test]
    fn catalogue_has_unique_ids_and_valid_defaults() {
        let mut ids: Vec<&str> = ACTIONS.iter().map(|def| def.id).collect();
        ids.sort_unstable();
        let count = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), count, "duplicate action id");
        for def in ACTIONS {
            for text in def.windows.iter().chain(def.mac.iter()) {
                let chord = Chord::parse(text)
                    .unwrap_or_else(|| panic!("{} has an unparsable default {text}", def.id));
                assert_eq!(
                    Chord::parse(&chord.canonical()),
                    Some(chord),
                    "{text} does not round-trip"
                );
            }
        }
    }

    #[test]
    fn catalogue_defaults_name_a_real_key() {
        // A default such as "Ctrl+Alt+1 to 9" parses (its key is "1 to 9") but can never match a press. Every key must be a
        // single character or one of the names canonical_key knows (it returns a known name unchanged).
        for def in ACTIONS {
            for text in def.windows.iter().chain(def.mac.iter()) {
                let chord = Chord::parse(text).unwrap();
                let single = chord.key.chars().count() == 1;
                let named = canonical_key(&chord.key) == chord.key && !chord.key.contains(' ')
                    || chord.key == "Print Screen";
                assert!(
                    single || named,
                    "{} default {text} has no real key ({})",
                    def.id,
                    chord.key
                );
            }
        }
    }

    #[test]
    fn catalogue_has_no_default_conflicts() {
        assert!(win().conflicts().is_empty(), "{:?}", win().conflicts());
        assert!(mac().conflicts().is_empty(), "{:?}", mac().conflicts());
    }

    #[test]
    fn parse_reads_modifiers_in_any_case_and_aliases() {
        assert_eq!(
            Chord::parse("ctrl+SHIFT+d"),
            Some(press("D", true, false, true))
        );
        assert_eq!(
            Chord::parse("Cmd+Option+Shift+D"),
            Some(press("D", true, true, true))
        );
        assert_eq!(
            Chord::parse("Alt+Print Screen").unwrap().key,
            "Print Screen"
        );
        assert_eq!(Chord::parse("Ctrl++"), Some(press("+", true, false, false)));
        assert_eq!(Chord::parse("Ctrl+="), Some(press("=", true, false, false)));
        assert_eq!(
            Chord::parse("pgup"),
            Some(press("PgUp", false, false, false))
        );
        assert_eq!(
            Chord::parse("esc"),
            Some(press("Escape", false, false, false))
        );
        assert_eq!(Chord::parse("f11"), Some(press("F11", false, false, false)));
        assert_eq!(Chord::parse("Ctrl+"), None);
        assert_eq!(Chord::parse(""), None);
    }

    #[test]
    fn canonical_round_trips_and_orders_modifiers() {
        let chord = press("d", true, true, true);
        assert_eq!(chord.canonical(), "Ctrl+Alt+Shift+D");
        assert_eq!(
            Chord::parse("Shift+Ctrl+d").unwrap().canonical(),
            "Ctrl+Shift+D"
        );
    }

    #[test]
    fn display_uses_words_on_windows_and_symbols_on_mac() {
        let chord = press("D", true, false, true);
        assert_eq!(chord.display(Platform::Other, Style::Text), "Ctrl+Shift+D");
        assert_eq!(chord.display(Platform::Mac, Style::Text), "Cmd+Shift+D");
        assert_eq!(chord.display(Platform::Mac, Style::Symbols), "⌘⇧D");
        // Symbols are macOS only.
        assert_eq!(
            chord.display(Platform::Other, Style::Symbols),
            "Ctrl+Shift+D"
        );
        let arrow = press("Up", true, true, false);
        assert_eq!(arrow.display(Platform::Mac, Style::Symbols), "⌘⌥↑");
        assert_eq!(arrow.display(Platform::Other, Style::Text), "Ctrl+Alt+Up");
        assert_eq!(
            press("Escape", false, false, false).display(Platform::Other, Style::Text),
            "Esc"
        );
    }

    #[test]
    fn chips_split_modifiers_and_key() {
        assert_eq!(
            press("D", true, false, true).chips(Platform::Other, Style::Text),
            vec!["Ctrl", "Shift", "D"]
        );
        assert_eq!(
            press("D", true, true, false).chips(Platform::Mac, Style::Text),
            vec!["Cmd", "Option", "D"]
        );
        assert_eq!(
            press("Up", true, false, false).chips(Platform::Mac, Style::Symbols),
            vec!["Cmd", "↑"]
        );
    }

    #[test]
    fn lookup_matches_exact_modifiers_in_scope_order() {
        let keymap = win();
        let ctrl_shift_d = press("d", true, false, true);
        assert_eq!(
            keymap.lookup(&["editor"], &ctrl_shift_d),
            Some("editor.duplicate-below")
        );
        // Ctrl+Alt+Shift+D is a different chord: duplicate above.
        assert_eq!(
            keymap.lookup(&["editor"], &press("D", true, true, true)),
            Some("editor.duplicate-above")
        );
        // The editor's scope is not the global scope.
        assert_eq!(keymap.lookup(&["global"], &ctrl_shift_d), None);
        // Extra or missing modifiers do not match.
        assert_eq!(
            keymap.lookup(&["editor"], &press("D", true, false, false)),
            None
        );
        // Scopes are tried in the order given.
        assert_eq!(
            keymap.lookup(&["global", "editor"], &press("Enter", true, false, true)),
            Some("editor.add-block-end")
        );
    }

    #[test]
    fn lookup_treats_ctrl_and_cmd_as_the_primary_modifier() {
        // The editor reads Ctrl and Cmd both as `control || meta`, so one chord covers both platforms.
        let chord = press("A", true, false, true);
        assert_eq!(mac().lookup(&["editor"], &chord), Some("editor.select"));
        assert_eq!(win().lookup(&["editor"], &chord), Some("editor.select"));
    }

    #[test]
    fn overrides_replace_defaults_and_reset_restores_them() {
        let mut keymap = win();
        let id = "editor.select";
        keymap
            .set_binding(id, vec![press("J", true, false, true)])
            .unwrap();
        assert!(keymap.is_overridden(id));
        assert_eq!(
            keymap.lookup(&["editor"], &press("A", true, false, true)),
            None
        );
        assert_eq!(
            keymap.lookup(&["editor"], &press("J", true, false, true)),
            Some(id)
        );
        keymap.reset(id);
        assert!(!keymap.is_overridden(id));
        assert_eq!(
            keymap.lookup(&["editor"], &press("A", true, false, true)),
            Some(id)
        );
    }

    #[test]
    fn unbinding_and_setting_the_default_are_overrides() {
        let mut keymap = win();
        keymap.set_binding("editor.delete", Vec::new()).unwrap();
        assert!(keymap.is_overridden("editor.delete"));
        assert_eq!(keymap.text("editor.delete"), "");
        // Setting the default again removes the override rather than storing a copy of it.
        keymap
            .set_binding("editor.delete", vec![press("Backspace", true, false, true)])
            .unwrap();
        assert!(!keymap.is_overridden("editor.delete"));
    }

    #[test]
    fn unknown_action_is_an_error() {
        let mut keymap = win();
        assert_eq!(
            keymap.set_binding("nope", Vec::new()),
            Err(KeymapError::UnknownAction("nope".to_string()))
        );
    }

    #[test]
    fn reset_all_clears_every_override() {
        let mut keymap = win();
        keymap.set_binding("editor.select", Vec::new()).unwrap();
        keymap.set_binding("editor.comment", Vec::new()).unwrap();
        keymap.reset_all();
        assert!(!keymap.is_overridden("editor.select"));
        assert!(!keymap.is_overridden("editor.comment"));
    }

    #[test]
    fn overrides_round_trip_through_json() {
        let mut keymap = win();
        keymap
            .set_binding("editor.select", vec![press("J", true, false, true)])
            .unwrap();
        keymap.set_binding("editor.delete", Vec::new()).unwrap();
        let text = keymap.overrides_json();

        let mut loaded = win();
        loaded.load_overrides(&text).unwrap();
        assert_eq!(
            loaded.bindings("editor.select"),
            keymap.bindings("editor.select")
        );
        assert!(loaded.bindings("editor.delete").is_empty());
        assert!(!loaded.is_overridden("editor.comment"));
    }

    #[test]
    fn load_drops_unknown_ids_and_bad_chords_and_rejects_non_objects() {
        let mut keymap = win();
        keymap
            .load_overrides(r#"{"gone.action": ["Ctrl+K"], "editor.select": ["Ctrl+", "Ctrl+J"]}"#)
            .unwrap();
        assert!(!keymap.is_overridden("gone.action"));
        assert_eq!(
            keymap.bindings("editor.select"),
            vec![press("J", true, false, false)]
        );
        assert!(keymap.load_overrides("[]").is_err());
        assert!(keymap.load_overrides("not json").is_err());
    }

    #[test]
    fn conflicts_are_found_within_a_scope_only() {
        let mut keymap = win();
        // Same chord as the editor's Delete, in the editor scope.
        keymap
            .set_binding("editor.select", vec![press("Backspace", true, false, true)])
            .unwrap();
        let found = keymap.conflicts();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].scope, "editor");
        assert_eq!(found[0].chord, press("Backspace", true, false, true));
        assert_eq!(found[0].actions, vec!["editor.select", "editor.delete"]);

        // The same chord in another scope is not a conflict.
        let mut other = win();
        other
            .set_binding(
                "global.command-palette",
                vec![press("D", true, false, true)],
            )
            .unwrap();
        assert!(other.conflicts().is_empty());
    }

    #[test]
    fn conflicts_with_names_the_clashing_actions_before_a_rebind() {
        let keymap = win();
        assert_eq!(
            keymap.conflicts_with("editor.select", &press("D", true, false, true)),
            vec!["editor.duplicate-below"]
        );
        assert!(
            keymap
                .conflicts_with("editor.select", &press("J", true, false, true))
                .is_empty()
        );
    }

    #[test]
    fn text_gives_menu_labels_for_the_platform() {
        assert_eq!(win().text("editor.duplicate-below"), "Ctrl+Shift+D");
        assert_eq!(mac().text("editor.duplicate-below"), "Cmd+Shift+D");
        assert_eq!(mac().text("editor.duplicate-above"), "Cmd+Option+Shift+D");
        assert_eq!(win().text("system.snip-region"), "Print Screen");
        assert_eq!(win().text("no.such.action"), "");
    }

    #[test]
    fn default_editor_keys_match_the_editor_before_the_keymap() {
        let keymap = win();
        let cases = [
            ("A", true, false, true, "editor.select"),
            ("M", true, true, false, "editor.comment"),
            ("Up", true, false, true, "editor.move-up"),
            ("Down", true, false, true, "editor.move-down"),
            ("Up", true, true, false, "editor.add-above"),
            ("Down", true, true, false, "editor.add-below"),
            ("D", true, false, true, "editor.duplicate-below"),
            ("D", true, true, true, "editor.duplicate-above"),
            ("Backspace", true, false, true, "editor.delete"),
            ("Enter", true, false, true, "editor.add-block-end"),
        ];
        for (key, ctrl, alt, shift, id) in cases {
            assert_eq!(
                keymap.lookup(&["editor"], &press(key, ctrl, alt, shift)),
                Some(id),
                "{key} ctrl={ctrl} alt={alt} shift={shift}"
            );
        }
    }

    #[test]
    fn dialog_sections_group_rows_by_scope_group_in_order() {
        let keymap = mac();
        let sections = keymap.dialog_sections(&["global", "editor"]);
        let titles: Vec<&str> = sections.iter().map(|s| s.title).collect();
        assert!(titles.contains(&"Panes"));
        assert_eq!(titles.last(), Some(&"Editor"));
        let editor = sections.iter().find(|s| s.title == "Editor").unwrap();
        let select = editor
            .rows
            .iter()
            .find(|r| r.id == "editor.select")
            .unwrap();
        assert_eq!(select.bindings, vec![vec!["Cmd", "Shift", "A"]]);
    }

    #[test]
    fn dialog_row_of_an_unbound_action_has_no_bindings() {
        let mut keymap = win();
        keymap.set_binding("editor.select", Vec::new()).unwrap();
        let sections = keymap.dialog_sections(&["editor"]);
        let row = sections[0]
            .rows
            .iter()
            .find(|r| r.id == "editor.select")
            .unwrap();
        assert!(row.bindings.is_empty());
    }
}
