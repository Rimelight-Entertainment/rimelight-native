//! Rimelight keyboard shortcuts: chords (a key with its modifiers), matching a key press to an action in the active
//! scopes, display text for the shortcuts dialog and menus, user overrides saved as JSON, and conflict checks within a
//! scope. This crate is the engine only. Each app owns its action catalogue (a `Vec<ActionDef>` in its own crate) and
//! builds a [`Keymap`] from it. Plain Rust, no window, so its tests run alone.
//!
//! Chords are written as text: `"Ctrl+Alt+Shift+D"`, `"Alt+Left"`, `"Print Screen"`, `"Ctrl++"`. In a default, `Ctrl` is the
//! app's primary modifier: Ctrl on Windows and Linux, Cmd on macOS, and only that one. Ctrl on macOS (and Cmd elsewhere)
//! is not primary, so Ctrl+A and the like stay free for the OS and text fields. Matching takes the platform as a value
//! ([`Platform`]), so both platforms are testable on any OS, and the display names the key the platform uses.
//!
//! A chord matches exactly: Shift must be in the chord (or in its binding) for the press to match. Nothing falls back to
//! the unshifted chord.
//!
//! Scopes name where a shortcut applies (for example `space.window` or `media.image`). Each action belongs to exactly one
//! scope of one app. [`Keymap::lookup`] takes the scopes that are active, in priority order.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::RwLock;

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

    /// Whether this platform's primary modifier is held: Cmd (`meta`) on macOS, Ctrl (`control`) elsewhere. The other
    /// one never counts, so on macOS Ctrl+A is not a shortcut and on Windows the Windows key is not.
    pub fn primary_down(self, control: bool, meta: bool) -> bool {
        match self {
            Self::Mac => meta,
            Self::Other => control,
        }
    }
}

/// How a chord is written for people: words (`Ctrl+Shift+D`, `Cmd+Option+D`) or, on macOS, symbols (`⌘⌥D`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Text,
    Symbols,
}

/// The modifier keys of a chord. `ctrl` is the primary modifier: Ctrl on Windows and Linux, Cmd on macOS.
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

    /// The chord of a key press. `ctrl` is the primary modifier (see [`Platform::primary_down`]), `key` is the key's name or
    /// the character typed. A letter matches in either case. Shift is dropped for `+` and `?`: those characters are
    /// typed with Shift on most layouts (Shift+= and Shift+/ on US), so the press is the character, not Shift plus a key.
    pub fn from_press(key: &str, ctrl: bool, alt: bool, shift: bool) -> Self {
        let shift = shift && !matches!(key, "+" | "?");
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

    /// The parts of the chord as separate keycaps, for the key chips in the shortcuts dialog and the settings:
    /// `["Ctrl", "Shift", "D"]`. With [`Style::Symbols`] on macOS every modifier and every named key is a symbol, one cap
    /// each: `["⌘", "⇧", "D"]`, `["⌘", "↑"]`, `["⇧", "⇥"]`. Windows and Linux always get the words.
    pub fn chips(&self, platform: Platform, style: Style) -> Vec<String> {
        let symbols = style == Style::Symbols && platform == Platform::Mac;
        let mut caps = Vec::new();
        if self.mods.ctrl {
            caps.push(
                match (platform, symbols) {
                    (Platform::Mac, true) => "⌘",
                    (Platform::Mac, false) => "Cmd",
                    (Platform::Other, _) => "Ctrl",
                }
                .to_string(),
            );
        }
        if self.mods.alt {
            caps.push(
                match (platform, symbols) {
                    (Platform::Mac, true) => "⌥",
                    (Platform::Mac, false) => "Option",
                    (Platform::Other, _) => "Alt",
                }
                .to_string(),
            );
        }
        if self.mods.shift {
            caps.push(if symbols { "⇧" } else { "Shift" }.to_string());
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

/// The key name of a key press, from the text Slint reports for it. Slint sends special keys as control characters or
/// private-use codes (`Key.Escape` is U+001B, `Key.LeftArrow` U+F702, `Key.Back` U+F748). A printable key is its own
/// character, so it comes back unchanged. Names are the ones [`canonical_key`] knows.
pub fn key_name(text: &str) -> String {
    let mut chars = text.chars();
    let (Some(only), None) = (chars.next(), chars.next()) else {
        return text.to_string();
    };

    match only {
        '\u{0008}' => "Backspace".to_string(),
        // Backtab (U+0019) is Tab; `press_chord` adds the Shift.
        '\u{0009}' | '\u{0019}' => "Tab".to_string(),
        '\n' | '\r' => "Enter".to_string(),
        '\u{001b}' => "Escape".to_string(),
        '\u{007f}' => "Delete".to_string(),
        ' ' => "Space".to_string(),
        '\u{F700}' => "Up".to_string(),
        '\u{F701}' => "Down".to_string(),
        '\u{F702}' => "Left".to_string(),
        '\u{F703}' => "Right".to_string(),
        '\u{F704}'..='\u{F71B}' => format!("F{}", u32::from(only) - 0xF703),
        '\u{F727}' => "Insert".to_string(),
        '\u{F729}' => "Home".to_string(),
        '\u{F72B}' => "End".to_string(),
        '\u{F72C}' => "PgUp".to_string(),
        '\u{F72D}' => "PgDn".to_string(),
        '\u{F748}' => "Back".to_string(),
        _ => text.to_string(),
    }
}

/// The chord of a key press as an app reads it from Slint: the key's text, and the modifiers held down. The primary
/// modifier is Cmd (`meta`) on macOS and Ctrl (`control`) elsewhere, per `platform`; the other one is not a modifier of
/// the chord. On Windows and Linux, Ctrl+] arrives as the group separator (U+001D), which is read back as `]`. Backtab is
/// Shift+Tab.
pub fn press_chord(
    text: &str,
    control: bool,
    alt: bool,
    shift: bool,
    meta: bool,
    platform: Platform,
) -> Chord {
    let ctrl = platform.primary_down(control, meta);
    let shift = shift || text == "\u{0019}";
    let key = if text == "\u{001d}" && platform == Platform::Other {
        "]".to_string()
    } else {
        key_name(text)
    };
    Chord::from_press(&key, ctrl, alt, shift)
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
        "Enter" => "⏎",
        "Backspace" => "⌫",
        "Delete" => "⌦",
        "Tab" => "⇥",
        "Escape" => "⎋",
        _ => return None,
    })
}

/// One action of an app's catalogue. `scope` says where it applies, `group` is its heading in the shortcuts dialog, and
/// `windows` and `mac` are its default chords on each platform (an empty list means no key).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionDef {
    pub id: String,
    pub scope: String,
    pub group: String,
    pub label: String,
    pub windows: Vec<String>,
    pub mac: Vec<String>,
}

impl ActionDef {
    /// An action with its id, scope, dialog group, label, and default chords on Windows and on macOS.
    pub fn new(
        id: &str,
        scope: &str,
        group: &str,
        label: &str,
        windows: &[&str],
        mac: &[&str],
    ) -> Self {
        Self {
            id: id.to_string(),
            scope: scope.to_string(),
            group: group.to_string(),
            label: label.to_string(),
            windows: windows.iter().map(|text| text.to_string()).collect(),
            mac: mac.iter().map(|text| text.to_string()).collect(),
        }
    }
}

/// The default chords of `def` on `platform`, parsed. Text that does not parse is dropped (each app's catalogue test checks none).
fn default_chords(def: &ActionDef, platform: Platform) -> Vec<Chord> {
    let texts = match platform {
        Platform::Mac => &def.mac,
        Platform::Other => &def.windows,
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

/// The bindings of one app's catalogue for one platform, with the user's overrides on top.
#[derive(Clone, Debug)]
pub struct Keymap {
    platform: Platform,
    actions: Vec<ActionDef>,
    /// Overrides by action id. An empty list means the action is unbound. Only chords that differ from the default are kept.
    overrides: BTreeMap<String, Vec<Chord>>,
}

/// Two or more actions in one scope bound to the same chord.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub scope: String,
    pub chord: Chord,
    pub actions: Vec<String>,
}

/// One row of the shortcuts dialog: the action, and each of its chords as key caps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogRow {
    pub id: String,
    pub label: String,
    /// One entry per chord, the keys of each as caps. Empty when the action has no key.
    pub bindings: Vec<Vec<String>>,
}

/// A heading of the shortcuts dialog and its rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogSection {
    pub title: String,
    pub rows: Vec<DialogRow>,
}

/// One row of the keyboard shortcuts settings: an action, each of its chords as key caps, whether it still has its
/// default keys, and a warning naming the other actions of its scope that use one of its chords (empty when none). The
/// warning is advisory: the binding is still saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsRow {
    pub id: String,
    pub label: String,
    /// One entry per chord, the keys of each as caps. Empty when the action has no key.
    pub chords: Vec<Vec<String>>,
    pub is_default: bool,
    pub conflict: String,
}

/// A group of the keyboard shortcuts settings and its rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsSection {
    pub title: String,
    pub rows: Vec<SettingsRow>,
}

impl Keymap {
    /// The keymap of `actions` (an app's catalogue) for `platform`, with no overrides. Catalogue order decides within a scope.
    pub fn new(actions: Vec<ActionDef>, platform: Platform) -> Self {
        Self {
            platform,
            actions,
            overrides: BTreeMap::new(),
        }
    }

    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Every action of the catalogue, in catalogue order.
    pub fn actions(&self) -> &[ActionDef] {
        &self.actions
    }

    /// Every scope the catalogue uses, each once, in catalogue order. An app passes them all to [`Keymap::dialog_sections`].
    pub fn scopes(&self) -> Vec<&str> {
        let mut scopes: Vec<&str> = Vec::new();
        for def in &self.actions {
            if !scopes.contains(&def.scope.as_str()) {
                scopes.push(def.scope.as_str());
            }
        }
        scopes
    }

    /// The action with this id.
    pub fn action(&self, id: &str) -> Option<&ActionDef> {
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
    pub fn lookup(&self, scopes: &[&str], chord: &Chord) -> Option<&str> {
        for scope in scopes {
            for def in self.actions.iter().filter(|def| def.scope == *scope) {
                if self.bindings(&def.id).contains(chord) {
                    return Some(def.id.as_str());
                }
            }
        }
        None
    }

    /// The other actions in `id`'s scope that already use `chord`. Empty when rebinding `id` to it is free.
    pub fn conflicts_with(&self, id: &str, chord: &Chord) -> Vec<&str> {
        let Some(scope) = self.action(id).map(|def| def.scope.clone()) else {
            return Vec::new();
        };
        self.actions
            .iter()
            .filter(|def| def.scope == scope && def.id != id)
            .filter(|def| self.bindings(&def.id).contains(chord))
            .map(|def| def.id.as_str())
            .collect()
    }

    /// Every chord that two or more actions of one scope use now.
    pub fn conflicts(&self) -> Vec<Conflict> {
        let mut seen: Vec<(&str, Chord, Vec<&str>)> = Vec::new();
        for def in &self.actions {
            for chord in self.bindings(&def.id) {
                let found = seen
                    .iter()
                    .position(|(scope, known, _)| *scope == def.scope && *known == chord);
                match found {
                    Some(index) => {
                        let ids = &mut seen[index].2;
                        if !ids.contains(&def.id.as_str()) {
                            ids.push(def.id.as_str());
                        }
                    }
                    None => seen.push((def.scope.as_str(), chord, vec![def.id.as_str()])),
                }
            }
        }
        seen.into_iter()
            .filter(|(_, _, ids)| ids.len() > 1)
            .map(|(scope, chord, actions)| Conflict {
                scope: scope.to_string(),
                chord,
                actions: actions.into_iter().map(str::to_string).collect(),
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
                    id: def.id.clone(),
                    label: def.label.clone(),
                    bindings: self
                        .bindings(&def.id)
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
                        title: def.group.clone(),
                        rows: vec![row],
                    }),
                }
            }
        }
        sections
    }

    /// Whether any action has an override (so "Reset all" has something to do).
    pub fn any_overridden(&self) -> bool {
        !self.overrides.is_empty()
    }

    /// The keyboard shortcuts settings: every action of the catalogue, grouped by its dialog group in catalogue order.
    /// `query` keeps the rows whose label, group or key text contains it (ignoring case and surrounding spaces); an empty
    /// query keeps all. A group left with no rows is dropped.
    pub fn settings_sections(&self, query: &str) -> Vec<SettingsSection> {
        let needle = query.trim().to_lowercase();
        let mut sections: Vec<SettingsSection> = Vec::new();
        for def in &self.actions {
            let chords = self.bindings(&def.id);
            let matches = needle.is_empty()
                || def.label.to_lowercase().contains(&needle)
                || def.group.to_lowercase().contains(&needle)
                || chords.iter().any(|chord| {
                    // Whole keys, not substrings: "ctrl+shift+d" must not find Ctrl+Shift+Down. Only modifiers typed
                    // ("ctrl+shift") lists every chord using them; once a key is typed, the chord must be exactly that.
                    let text = chord.display(self.platform, Style::Text).to_lowercase();
                    let mut keys: Vec<&str> = text.split('+').collect();
                    let mut typed: Vec<&str> = needle
                        .split('+')
                        .map(str::trim)
                        .filter(|k| !k.is_empty())
                        .collect();
                    const MODIFIERS: [&str; 6] = ["ctrl", "cmd", "alt", "option", "shift", "meta"];
                    let only_modifiers = typed.iter().all(|k| MODIFIERS.contains(k));
                    if !needle.contains('+') {
                        false
                    } else if only_modifiers {
                        typed.iter().all(|k| keys.contains(k))
                    } else {
                        keys.sort_unstable();
                        typed.sort_unstable();
                        keys == typed
                    }
                });
            if !matches {
                continue;
            }
            let row = SettingsRow {
                id: def.id.clone(),
                label: def.label.clone(),
                chords: chords
                    .iter()
                    .map(|chord| chord.chips(self.platform, Style::Symbols))
                    .collect(),
                is_default: !self.is_overridden(&def.id),
                conflict: self.conflict_text(&def.id),
            };
            match sections
                .iter()
                .position(|section| section.title == def.group)
            {
                Some(index) => sections[index].rows.push(row),
                None => sections.push(SettingsSection {
                    title: def.group.clone(),
                    rows: vec![row],
                }),
            }
        }
        sections
    }

    /// The warning for `id`: the labels of the other actions of its scope that use one of its chords, or empty.
    fn conflict_text(&self, id: &str) -> String {
        let mut others: Vec<&str> = Vec::new();
        for chord in self.bindings(id) {
            for other in self.conflicts_with(id, &chord) {
                if !others.contains(&other) {
                    others.push(other);
                }
            }
        }
        let labels: Vec<&str> = others
            .iter()
            .filter_map(|other| self.action(other).map(|def| def.label.as_str()))
            .collect();
        if labels.is_empty() {
            String::new()
        } else {
            format!("Also used by {}.", labels.join(", "))
        }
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

/// The keymap the running app uses. Each app sets it once at startup, from its own catalogue and its overrides file,
/// with [`set_current`]. Until then it is empty and no key matches.
static CURRENT: RwLock<Option<Keymap>> = RwLock::new(None);

/// A copy of the keymap the running app uses (empty before the app sets one).
pub fn current() -> Keymap {
    CURRENT
        .read()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_else(|| Keymap::new(Vec::new(), Platform::current()))
}

/// Makes `keymap` the one the running app uses (after the user's overrides load, or after a change).
pub fn set_current(keymap: Keymap) {
    if let Ok(mut guard) = CURRENT.write() {
        *guard = Some(keymap);
    }
}

/// Writes the keymap's overrides to `path` (an app's `keybindings.json`), creating its folder when needed.
pub fn save_overrides(keymap: &Keymap, path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, keymap.overrides_json())
}

/// Changes the running keymap. `change` runs on a copy of it; when that succeeds the overrides are saved to `path` and the
/// copy becomes the running keymap. A change that fails leaves the running keymap and the file as they were.
pub fn change_current(
    path: &Path,
    change: impl FnOnce(&mut Keymap) -> Result<(), KeymapError>,
) -> std::io::Result<()> {
    let mut keymap = current();
    change(&mut keymap).map_err(std::io::Error::other)?;
    save_overrides(&keymap, path)?;
    set_current(keymap);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small action list for the engine's tests. Apps build their own catalogues; the engine knows none.
    fn test_actions() -> Vec<ActionDef> {
        vec![
            ActionDef::new(
                "global.command-palette",
                "global",
                "Navigation",
                "Open the palette",
                &["Ctrl+K"],
                &["Ctrl+K"],
            ),
            ActionDef::new(
                "global.show-shortcuts",
                "global",
                "Navigation",
                "Show this list",
                &["?"],
                &["?"],
            ),
            ActionDef::new(
                "global.switch-workspace-1",
                "global",
                "Navigation",
                "Switch to workspace 1",
                &["Ctrl+Alt+1"],
                &["Ctrl+Alt+1"],
            ),
            ActionDef::new(
                "global.switch-workspace-9",
                "global",
                "Navigation",
                "Switch to workspace 9",
                &["Ctrl+Alt+9"],
                &["Ctrl+Alt+9"],
            ),
            ActionDef::new(
                "global.zoom-in",
                "global",
                "Window",
                "Zoom in",
                &["Ctrl+=", "Ctrl++"],
                &["Ctrl+=", "Ctrl++"],
            ),
            ActionDef::new(
                "global.zoom-out",
                "global",
                "Window",
                "Zoom out",
                &["Ctrl+-"],
                &["Ctrl+-"],
            ),
            ActionDef::new(
                "global.back",
                "global",
                "Panes",
                "Back",
                &["Alt+Left"],
                &["Alt+Left", "Ctrl+["],
            ),
            ActionDef::new(
                "global.forward",
                "global",
                "Panes",
                "Forward",
                &["Alt+Right", "Ctrl+]"],
                &["Alt+Right", "Ctrl+]"],
            ),
            ActionDef::new(
                "global.reopen-tab",
                "global",
                "Panes",
                "Reopen the last tab",
                &["Ctrl+Alt+Shift+T"],
                &["Ctrl+Alt+Shift+T"],
            ),
            ActionDef::new(
                "global.new-workspace",
                "global",
                "Create",
                "New workspace",
                &["Ctrl+Alt+T"],
                &["Ctrl+Alt+T"],
            ),
            ActionDef::new(
                "global.close-workspace",
                "global",
                "Panes",
                "Close the workspace",
                &["Ctrl+Alt+W"],
                &["Ctrl+Alt+W"],
            ),
            ActionDef::new(
                "global.reopen-workspace",
                "global",
                "Panes",
                "Reopen the workspace",
                &["Ctrl+Alt+Shift+W"],
                &["Ctrl+Alt+Shift+W"],
            ),
            ActionDef::new(
                "global.quick-action",
                "global",
                "Create",
                "Quick action",
                &["Ctrl+Alt+N"],
                &["Ctrl+Alt+N"],
            ),
            ActionDef::new(
                "global.fullscreen",
                "global",
                "Window",
                "Fullscreen",
                &["F11"],
                &["F11"],
            ),
            ActionDef::new(
                "global.pin-on-top",
                "global",
                "Window",
                "Pin on top",
                &["F12"],
                &["F12"],
            ),
            ActionDef::new(
                "global.system-back",
                "global",
                "Navigation",
                "Android Back",
                &["Back"],
                &["Back"],
            ),
            ActionDef::new(
                "editor.select",
                "editor",
                "Editor",
                "Select the block",
                &["Ctrl+Shift+A"],
                &["Ctrl+Shift+A"],
            ),
            ActionDef::new(
                "editor.comment",
                "editor",
                "Editor",
                "Comment",
                &["Ctrl+Alt+M"],
                &["Ctrl+Alt+M"],
            ),
            ActionDef::new(
                "editor.move-up",
                "editor",
                "Editor",
                "Move up",
                &["Ctrl+Shift+Up"],
                &["Ctrl+Shift+Up"],
            ),
            ActionDef::new(
                "editor.move-down",
                "editor",
                "Editor",
                "Move down",
                &["Ctrl+Shift+Down"],
                &["Ctrl+Shift+Down"],
            ),
            ActionDef::new(
                "editor.add-above",
                "editor",
                "Editor",
                "Add above",
                &["Ctrl+Alt+Up"],
                &["Ctrl+Alt+Up"],
            ),
            ActionDef::new(
                "editor.add-below",
                "editor",
                "Editor",
                "Add below",
                &["Ctrl+Alt+Down"],
                &["Ctrl+Alt+Down"],
            ),
            ActionDef::new(
                "editor.duplicate-below",
                "editor",
                "Editor",
                "Duplicate below",
                &["Ctrl+Shift+D"],
                &["Ctrl+Shift+D"],
            ),
            ActionDef::new(
                "editor.duplicate-above",
                "editor",
                "Editor",
                "Duplicate above",
                &["Ctrl+Alt+Shift+D"],
                &["Ctrl+Alt+Shift+D"],
            ),
            ActionDef::new(
                "editor.delete",
                "editor",
                "Editor",
                "Delete",
                &["Ctrl+Shift+Backspace"],
                &["Ctrl+Shift+Backspace"],
            ),
            ActionDef::new(
                "editor.add-block-end",
                "editor",
                "Editor",
                "Add at end",
                &["Ctrl+Shift+Enter"],
                &["Ctrl+Shift+Enter"],
            ),
            ActionDef::new(
                "system.snip-region",
                "system",
                "Screenshots",
                "Snip",
                &["Print Screen"],
                &["Print Screen"],
            ),
            ActionDef::new(
                "personal.cancel-quick-add",
                "personal",
                "Editing",
                "Close quick add",
                &["Escape"],
                &["Escape"],
            ),
            ActionDef::new(
                "image.save",
                "image",
                "Image",
                "Save",
                &["Ctrl+S"],
                &["Ctrl+S"],
            ),
            ActionDef::new(
                "image.save-as",
                "image",
                "Image",
                "Save as",
                &["Ctrl+Shift+S"],
                &["Ctrl+Shift+S"],
            ),
            ActionDef::new(
                "player.toggle-play",
                "player",
                "Audio",
                "Play or pause",
                &["Space", "K"],
                &["Space", "K"],
            ),
            ActionDef::new(
                "player.seek-back",
                "player",
                "Audio",
                "Back",
                &["Left", "Shift+Left"],
                &["Left", "Shift+Left"],
            ),
            ActionDef::new(
                "player.seek-forward",
                "player",
                "Audio",
                "Forward",
                &["Right", "Shift+Right"],
                &["Right", "Shift+Right"],
            ),
            ActionDef::new(
                "player.subs-earlier",
                "player",
                "Audio",
                "Subtitles earlier",
                &["G"],
                &["G"],
            ),
            ActionDef::new(
                "player.subs-smaller",
                "player",
                "Audio",
                "Subtitle text smaller",
                &["Shift+G"],
                &["Shift+G"],
            ),
            ActionDef::new(
                "text.save-as",
                "text",
                "Text",
                "Save as",
                &["Ctrl+Shift+S"],
                &["Ctrl+Shift+S"],
            ),
            ActionDef::new(
                "text.undo",
                "text",
                "Text",
                "Undo",
                &["Ctrl+Z"],
                &["Ctrl+Z"],
            ),
            ActionDef::new(
                "text.redo",
                "text",
                "Text",
                "Redo",
                &["Ctrl+Shift+Z", "Ctrl+Y"],
                &["Ctrl+Shift+Z", "Ctrl+Y"],
            ),
        ]
    }

    fn win() -> Keymap {
        Keymap::new(test_actions(), Platform::Other)
    }

    fn mac() -> Keymap {
        Keymap::new(test_actions(), Platform::Mac)
    }

    fn press(key: &str, ctrl: bool, alt: bool, shift: bool) -> Chord {
        Chord::from_press(key, ctrl, alt, shift)
    }

    #[test]
    fn test_list_has_unique_ids_and_valid_defaults() {
        let actions = test_actions();
        let mut ids: Vec<&str> = actions.iter().map(|def| def.id.as_str()).collect();
        ids.sort_unstable();
        let count = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), count, "duplicate action id");
        for def in &actions {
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
    fn test_list_defaults_name_a_real_key() {
        // A default such as "Ctrl+Alt+1 to 9" parses (its key is "1 to 9") but can never match a press. Every key must be a
        // single character or one of the names canonical_key knows (it returns a known name unchanged).
        for def in test_actions() {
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
    fn test_list_has_no_default_conflicts() {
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
            vec!["⌘", "↑"]
        );
    }

    #[test]
    fn chips_use_mac_symbols_for_modifiers_and_named_keys_only_on_mac() {
        assert_eq!(
            press("D", true, true, true).chips(Platform::Mac, Style::Symbols),
            vec!["⌘", "⌥", "⇧", "D"]
        );
        assert_eq!(
            press("Enter", false, false, false).chips(Platform::Mac, Style::Symbols),
            vec!["⏎"]
        );
        assert_eq!(
            press("Backspace", false, false, false).chips(Platform::Mac, Style::Symbols),
            vec!["⌫"]
        );
        assert_eq!(
            press("Delete", false, false, false).chips(Platform::Mac, Style::Symbols),
            vec!["⌦"]
        );
        assert_eq!(
            press("Escape", false, false, false).chips(Platform::Mac, Style::Symbols),
            vec!["⎋"]
        );
        assert_eq!(
            press("Tab", false, false, true).chips(Platform::Mac, Style::Symbols),
            vec!["⇧", "⇥"]
        );
        // Windows and Linux keep the words whatever the style.
        assert_eq!(
            press("D", true, true, true).chips(Platform::Other, Style::Symbols),
            vec!["Ctrl", "Alt", "Shift", "D"]
        );
        assert_eq!(
            press("Enter", false, false, false).chips(Platform::Other, Style::Symbols),
            vec!["Enter"]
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
    fn lookup_uses_cmd_on_mac_and_ctrl_elsewhere() {
        // The same catalogue chord (Ctrl+Shift+A) is Cmd+Shift+A on macOS and Ctrl+Shift+A on Windows and Linux.
        // Physical Ctrl+Shift+A: the primary on Windows and Linux, nothing on macOS.
        let ctrl_on_win = press_chord("A", true, false, true, false, Platform::Other);
        assert_eq!(
            win().lookup(&["editor"], &ctrl_on_win),
            Some("editor.select")
        );
        let ctrl_on_mac = press_chord("A", true, false, true, false, Platform::Mac);
        assert_eq!(mac().lookup(&["editor"], &ctrl_on_mac), None);
        // Physical Meta (Cmd / Windows key)+Shift+A: the primary on macOS, nothing elsewhere.
        let cmd_on_mac = press_chord("A", false, false, true, true, Platform::Mac);
        assert_eq!(
            mac().lookup(&["editor"], &cmd_on_mac),
            Some("editor.select")
        );
        let meta_on_win = press_chord("A", false, false, true, true, Platform::Other);
        assert_eq!(win().lookup(&["editor"], &meta_on_win), None);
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
        assert_eq!(
            found[0].actions,
            vec!["editor.select".to_string(), "editor.delete".to_string()]
        );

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
    fn empty_keymap_matches_nothing() {
        let keymap = Keymap::new(Vec::new(), Platform::Other);
        assert_eq!(
            keymap.lookup(&["global"], &press("K", true, false, false)),
            None
        );
        assert_eq!(keymap.text("global.command-palette"), "");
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
        let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"Panes"));
        assert_eq!(titles.last(), Some(&"Editor"));
        let editor = sections.iter().find(|s| s.title == "Editor").unwrap();
        let select = editor
            .rows
            .iter()
            .find(|r| r.id == "editor.select")
            .unwrap();
        assert_eq!(select.bindings, vec![vec!["⌘", "⇧", "A"]]);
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

    #[test]
    fn plus_and_question_mark_ignore_shift() {
        // Shift+= types "+" and Shift+/ types "?" on US layouts: the press is the character.
        assert_eq!(
            press("+", true, false, true),
            press("+", true, false, false)
        );
        assert_eq!(press("?", false, false, true), Chord::parse("?").unwrap());
        // Other keys keep Shift.
        assert!(press("=", true, false, true).mods.shift);
    }

    #[test]
    fn key_name_reads_slint_key_text() {
        assert_eq!(key_name("\u{001b}"), "Escape");
        assert_eq!(key_name("\u{F702}"), "Left");
        assert_eq!(key_name("\u{F70E}"), "F11");
        assert_eq!(key_name("\u{F70F}"), "F12");
        assert_eq!(key_name("\u{F748}"), "Back");
        assert_eq!(key_name("\n"), "Enter");
        assert_eq!(key_name(" "), "Space");
        assert_eq!(key_name("\u{F72D}"), "PgDn");
        // A printable key is its own text.
        assert_eq!(key_name("k"), "k");
        assert_eq!(key_name("?"), "?");
    }

    #[test]
    fn press_chord_makes_cmd_primary_on_mac_only() {
        // Mac: Cmd (meta) is the primary modifier; Ctrl is not, so Ctrl+K is left to the OS and text fields.
        assert_eq!(
            press_chord("k", false, false, false, true, Platform::Mac),
            press("k", true, false, false)
        );
        assert_eq!(
            press_chord("k", true, false, false, false, Platform::Mac),
            press("k", false, false, false)
        );
        assert_eq!(
            press_chord("a", true, false, false, false, Platform::Mac),
            press("a", false, false, false)
        );
        // Windows and Linux: Ctrl is primary; the Windows key (meta) is not.
        assert_eq!(
            press_chord("k", true, false, false, false, Platform::Other),
            press("k", true, false, false)
        );
        assert_eq!(
            press_chord("k", false, false, false, true, Platform::Other),
            press("k", false, false, false)
        );
    }

    #[test]
    fn ctrl_keys_are_not_shortcuts_on_mac() {
        // Ctrl+K opens the palette on Windows, but on macOS Ctrl+K is free (Cmd+K is the palette there).
        let win_palette = press_chord("k", true, false, false, false, Platform::Other);
        assert_eq!(
            win().lookup(&["global"], &win_palette),
            Some("global.command-palette")
        );
        let ctrl_k_on_mac = press_chord("k", true, false, false, false, Platform::Mac);
        assert_eq!(mac().lookup(&["global"], &ctrl_k_on_mac), None);
        let cmd_k_on_mac = press_chord("k", false, false, false, true, Platform::Mac);
        assert_eq!(
            mac().lookup(&["global"], &cmd_k_on_mac),
            Some("global.command-palette")
        );
        // Ctrl+A on macOS is not the editor's select either, even though Ctrl+Shift+A is on Windows.
        let ctrl_shift_a_on_mac = press_chord("A", true, false, true, false, Platform::Mac);
        assert_eq!(mac().lookup(&["editor"], &ctrl_shift_a_on_mac), None);
    }

    #[test]
    fn press_chord_reads_backtab_and_group_separator() {
        assert_eq!(
            press_chord("\u{0019}", false, false, false, false, Platform::Other),
            press("Tab", false, false, true)
        );
        // Ctrl+] is the group separator on Windows and Linux, and `]` on the chord.
        assert_eq!(
            press_chord("\u{001d}", true, false, false, false, Platform::Other),
            press("]", true, false, false)
        );
    }

    #[test]
    fn zoom_accepts_both_plus_spellings_and_ignores_shift_for_plus() {
        let win = win();
        let zoom_in = Some("global.zoom-in");
        // Ctrl+= and Ctrl+Shift+= (which types "+") both zoom in, and so does Ctrl++.
        assert_eq!(
            win.lookup(
                &["global"],
                &press_chord("=", true, false, false, false, Platform::Other)
            ),
            zoom_in
        );
        assert_eq!(
            win.lookup(
                &["global"],
                &press_chord("+", true, false, true, false, Platform::Other)
            ),
            zoom_in
        );
        assert_eq!(
            win.lookup(
                &["global"],
                &press_chord("+", true, false, false, false, Platform::Other)
            ),
            zoom_in
        );
        assert_eq!(
            win.lookup(
                &["global"],
                &press_chord("-", true, false, false, false, Platform::Other)
            ),
            Some("global.zoom-out")
        );
        // Cmd works for zoom on macOS.
        assert_eq!(
            mac().lookup(
                &["global"],
                &press_chord("=", false, false, false, true, Platform::Mac)
            ),
            zoom_in
        );
    }

    #[test]
    fn shift_matches_only_an_exact_chord() {
        let keymap = win();
        // Shift+Left and Left are both seeks (Shift makes the step 30 seconds); both are bindings of their own.
        assert_eq!(
            keymap.lookup(&["player"], &press("Left", false, false, true)),
            Some("player.seek-back")
        );
        assert_eq!(
            keymap.lookup(&["player"], &press("Left", false, false, false)),
            Some("player.seek-back")
        );
        // Shift+G is its own binding (subtitle size), not the plain G (subtitle delay).
        assert_eq!(
            keymap.lookup(&["player"], &press("G", false, false, true)),
            Some("player.subs-smaller")
        );
        assert_eq!(
            keymap.lookup(&["player"], &press("G", false, false, false)),
            Some("player.subs-earlier")
        );
        // Ctrl+Shift+Z is redo; Ctrl+Z is undo.
        assert_eq!(
            keymap.lookup(&["text"], &press("Z", true, false, true)),
            Some("text.redo")
        );
        assert_eq!(
            keymap.lookup(&["text"], &press("Z", true, false, false)),
            Some("text.undo")
        );
        // A shifted chord with no binding of its own matches nothing; the plain chord does not answer for it.
        assert_eq!(
            keymap.lookup(&["player"], &press("K", false, false, true)),
            None
        );
        assert_eq!(
            keymap.lookup(&["player"], &press("Space", false, false, true)),
            None
        );
        assert_eq!(
            keymap.lookup(&["text"], &press("Q", true, false, true)),
            None
        );
        // Ctrl+Shift+S is its own binding (Save as) on the image and text tabs.
        assert_eq!(
            keymap.lookup(&["text"], &press("S", true, false, true)),
            Some("text.save-as")
        );
        assert_eq!(
            keymap.lookup(&["image"], &press("S", true, false, true)),
            Some("image.save-as")
        );
        assert_eq!(
            keymap.lookup(&["image"], &press("S", true, false, false)),
            Some("image.save")
        );
    }

    fn settings_row<'a>(sections: &'a [SettingsSection], id: &str) -> &'a SettingsRow {
        sections
            .iter()
            .flat_map(|section| section.rows.iter())
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("no settings row {id}"))
    }

    #[test]
    fn settings_rows_show_every_action_with_its_keys_and_default_state() {
        let keymap = win();
        let sections = keymap.settings_sections("");
        let total: usize = sections.iter().map(|section| section.rows.len()).sum();
        assert_eq!(total, keymap.actions().len());
        let select = settings_row(&sections, "editor.select");
        assert!(select.is_default);
        assert!(select.conflict.is_empty());
        assert_eq!(select.chords, vec![vec!["Ctrl", "Shift", "A"]]);
        // A sectioned group keeps its dialog title.
        assert!(sections.iter().any(|section| section.title == "Editor"));
    }

    #[test]
    fn settings_row_warns_about_a_same_scope_conflict_and_is_not_default() {
        let mut keymap = win();
        keymap
            .set_binding("editor.select", vec![press("D", true, false, true)])
            .unwrap();
        let sections = keymap.settings_sections("");
        let select = settings_row(&sections, "editor.select");
        assert!(!select.is_default);
        assert_eq!(select.conflict, "Also used by Duplicate below.");
        assert_eq!(select.chords, vec![vec!["Ctrl", "Shift", "D"]]);
        // The other action of the pair names the first one back.
        let duplicate = settings_row(&sections, "editor.duplicate-below");
        assert_eq!(duplicate.conflict, "Also used by Select the block.");
        assert!(keymap.any_overridden());
    }

    #[test]
    fn settings_search_filters_by_label_group_and_key_text() {
        let keymap = win();
        let by_label = keymap.settings_sections("  PALETTE ");
        let ids: Vec<&str> = by_label
            .iter()
            .flat_map(|section| section.rows.iter())
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(ids, vec!["global.command-palette"]);
        // A key's text finds the rows that use it (Ctrl+Shift+D: duplicate below only).
        let by_key = keymap.settings_sections("ctrl+shift+d");
        let found: Vec<&str> = by_key
            .iter()
            .flat_map(|section| section.rows.iter())
            .map(|row| row.id.as_str())
            .collect();
        assert_eq!(found, vec!["editor.duplicate-below"]);
        // A group name finds its rows; no match gives no sections at all.
        assert!(keymap.settings_sections("zzz-no-match").is_empty());
        assert!(
            keymap
                .settings_sections("window")
                .iter()
                .all(|s| !s.rows.is_empty())
        );
    }

    #[test]
    fn settings_row_of_a_reset_action_is_default_again() {
        let mut keymap = win();
        keymap.set_binding("editor.select", Vec::new()).unwrap();
        assert!(!settings_row(&keymap.settings_sections(""), "editor.select").is_default);
        keymap.reset("editor.select");
        assert!(settings_row(&keymap.settings_sections(""), "editor.select").is_default);
        assert!(!keymap.any_overridden());
    }

    #[test]
    fn overrides_save_to_a_file_and_load_back() {
        let dir =
            std::env::temp_dir().join(format!("rimelight-keymap-save-{}", std::process::id()));
        let path = dir.join("keybindings.json");
        let mut keymap = win();
        keymap
            .set_binding("editor.select", vec![press("J", true, false, true)])
            .unwrap();
        keymap.set_binding("editor.delete", Vec::new()).unwrap();
        save_overrides(&keymap, &path).unwrap();

        let mut loaded = win();
        loaded
            .load_overrides(&std::fs::read_to_string(&path).unwrap())
            .unwrap();
        assert_eq!(
            loaded.bindings("editor.select"),
            keymap.bindings("editor.select")
        );
        assert!(loaded.bindings("editor.delete").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn change_current_saves_and_becomes_the_running_keymap_only_on_success() {
        let dir =
            std::env::temp_dir().join(format!("rimelight-keymap-change-{}", std::process::id()));
        let path = dir.join("keybindings.json");
        set_current(win());
        change_current(&path, |keymap| {
            keymap.set_binding("editor.comment", vec![press("J", true, true, false)])
        })
        .unwrap();
        assert_eq!(
            current().bindings("editor.comment"),
            vec![press("J", true, true, false)]
        );
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("editor.comment")
        );

        // An unknown action is refused: nothing changes in the running keymap or the file.
        let before = std::fs::read_to_string(&path).unwrap();
        let refused = change_current(&path, |keymap| {
            keymap.set_binding("no.such.action", Vec::new())
        });
        assert!(refused.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert_eq!(
            current().bindings("editor.comment"),
            vec![press("J", true, true, false)]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
