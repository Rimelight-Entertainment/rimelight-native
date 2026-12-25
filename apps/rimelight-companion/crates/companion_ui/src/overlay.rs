//! The small windows over the game. The quick lookup (ui/lookup.slint) opens and closes with a key that works in every program. It
//! reads the content this app already has, so it needs no connection. The window is made the first time it opens.

use std::cell::RefCell;

use companion_core::nav::{Route, kind_icon};
use companion_core::pack::{Page, markdown};
use companion_overlay_slint::{Lookup, LookupFact, LookupPage, LookupRow, LookupWindow};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use rimelight_keymap::{Chord, Platform, Style};
use rimelight_ui_kit::theme::Mode;
use slint::winit_030::{EventResult, WinitWindowAccessor as _, winit};
use slint::{ComponentHandle as _, PhysicalPosition, SharedString, Weak};

use crate::generated::{AppWindow, Companion, Overlays};
use crate::keymap::QUICK_LOOKUP;
use crate::pages::{self, ask, model, styled};
use crate::theme;

/// The most names the lookup lists. More doesn't fit in the window.
const FOUND: usize = 8;
/// The most facts a page shows here.
const FACTS: usize = 14;
/// The most letters of a page's introduction.
const INTRO: usize = 280;

#[derive(Default)]
struct State {
    app: Weak<AppWindow>,
    lookup: Option<LookupWindow>,
    /// Set with the window, before it is made too.
    theme: Mode,
    on: bool,
    keys: Option<GlobalHotKeyManager>,
    registered: Vec<HotKey>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn lookup() -> Option<LookupWindow> {
    STATE.with(|state| {
        let state = state.borrow();
        state.lookup.as_ref().map(|window| window.clone_strong())
    })
}

pub fn start(ui: &AppWindow, on: bool) {
    let keys = GlobalHotKeyManager::new()
        .inspect_err(|e| rimelight_platform::log_line(&format!("no keys over the game: {e}")));
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.app = ui.as_weak();
        state.keys = keys.ok();
    });
    GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Pressed {
            let _ = slint::invoke_from_event_loop(toggle);
        }
    }));
    ui.global::<Overlays>().on_open_lookup(open);
    turn(ui, on);
}

/// Turns the quick lookup on or off.
pub fn turn(ui: &AppWindow, on: bool) {
    STATE.with(|state| state.borrow_mut().on = on);
    ui.global::<Overlays>().set_lookup(on);
    register(ui);
}

/// Takes the lookup's shortcut in the whole system, or gives it back when the lookup is off. Also after a shortcut changed.
pub fn register(ui: &AppWindow) {
    let chords = rimelight_keymap::current().bindings(QUICK_LOOKUP);
    let shown = chords.first().map(words_of);
    let taken = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let state = &mut *state;
        let Some(keys) = &state.keys else {
            return true;
        };
        for old in state.registered.drain(..) {
            let _ = keys.unregister(old);
        }
        let mut taken = false;
        for chord in chords.iter().filter(|_| state.on) {
            let registered = hotkey(chord).and_then(|key| {
                keys.register(key).map_err(|e| e.to_string())?;
                Ok(key)
            });
            match registered {
                Ok(key) => state.registered.push(key),
                Err(reason) => {
                    taken = true;
                    rimelight_platform::log_line(&format!("{}: {reason}", words_of(chord)));
                }
            }
        }
        taken
    });
    let global = ui.global::<Overlays>();
    global.set_lookup_keys(shown.unwrap_or_default());
    global.set_lookup_taken(taken);
}

fn words_of(chord: &Chord) -> SharedString {
    chord.display(Platform::current(), Style::Text).into()
}

/// A shortcut as the system takes it.
fn hotkey(chord: &Chord) -> Result<HotKey, String> {
    let primary = match Platform::current() {
        Platform::Mac => "Super+",
        Platform::Other => "Ctrl+",
    };
    let mods = [
        (chord.mods.ctrl, primary),
        (chord.mods.alt, "Alt+"),
        (chord.mods.shift, "Shift+"),
    ];
    let mods: String = mods.iter().filter(|(on, _)| *on).map(|(_, m)| *m).collect();
    // The names that the two don't share.
    let key = match chord.key.as_str() {
        "PgUp" => "PageUp",
        "PgDn" => "PageDown",
        "Print Screen" => "PrintScreen",
        "+" => "=",
        "?" => "/",
        key => key,
    };
    let key = format!("{mods}{key}");
    key.parse().map_err(|e| format!("{e}"))
}

pub fn set_theme(mode: Mode) {
    STATE.with(|state| state.borrow_mut().theme = mode);
    if let Some(window) = lookup() {
        theme::lookup::set_mode(&window, mode);
    }
}

/// Asks the lookup to read the content again: there is a newer version, or another language.
pub fn show_again() {
    if let Some(window) = lookup() {
        let global = window.global::<Lookup>();
        global.set_has_content(pages::content().is_some());
        global.set_revision(global.get_revision().wrapping_add(1));
    }
}

fn toggle() {
    match lookup() {
        Some(window) if window.window().is_visible() => close(),
        _ => open(),
    }
}

fn close() {
    if let Some(window) = lookup() {
        let _ = window.hide();
    }
}

fn open() {
    let window = match lookup().map_or_else(make, Ok) {
        Ok(window) => window,
        Err(reason) => {
            rimelight_platform::log_line(&format!("the quick lookup: {reason}"));
            return;
        }
    };
    let keys = rimelight_keymap::current().bindings(QUICK_LOOKUP);
    let keys = keys.first().map(words_of).unwrap_or_default();
    window.global::<Lookup>().set_keys(keys);
    let portuguese = pages::language() == companion_core::Language::Portuguese;
    theme::lookup::install_ui_strings(&window, portuguese);
    show_again();
    window.invoke_begin();
    place(&window);
    if let Err(reason) = window.show() {
        rimelight_platform::log_line(&format!("the quick lookup: {reason}"));
        return;
    }
    // The system's window is there only after the first time it is shown.
    let weak = window.as_weak();
    let _ = slint::spawn_local(async move {
        let Some(window) = weak.upgrade() else { return };
        let Ok(system) = window.window().winit_window().await else {
            return;
        };
        #[cfg(windows)]
        {
            use winit::platform::windows::WindowExtWindows as _;
            system.set_skip_taskbar(true);
        }
        place(&window);
        system.focus_window();
        window.invoke_begin();
    });
}

fn make() -> Result<LookupWindow, slint::PlatformError> {
    let window = LookupWindow::new()?;
    // Its links are pages, which open in the app's own window.
    theme::lookup::install_ui(&window, open_in_app);
    theme::lookup::set_mode(&window, STATE.with(|state| state.borrow().theme));
    let global = window.global::<Lookup>();
    global.on_find(|words, _| model(find(&words)));
    global.on_page(|route, _| page(&route));
    global.on_open(|route| open_in_app(&route));
    global.on_close(close);
    // A click in the game puts it away.
    window.window().on_winit_window_event(|_, event| {
        if matches!(event, winit::event::WindowEvent::Focused(false)) {
            let _ = slint::invoke_from_event_loop(close);
        }
        EventResult::Propagate
    });
    STATE.with(|state| state.borrow_mut().lookup = Some(window.clone_strong()));
    Ok(window)
}

/// In the upper part of the screen the pointer is on, in the middle.
fn place(window: &LookupWindow) {
    if let Some((_, screen)) = rimelight_platform::cursor_monitor() {
        let width = window.window().size().width as i32;
        let x = screen.x + (screen.w - width).max(0) / 2;
        let position = PhysicalPosition::new(x, screen.y + screen.h / 10);
        window.window().set_position(position);
    }
}

fn open_in_app(route: &str) {
    close();
    let Some(ui) = STATE.with(|state| state.borrow().app.upgrade()) else {
        return;
    };
    let _ = ui.show();
    ui.window().set_minimized(false);
    let _ = ui
        .window()
        .with_winit_window(|system| system.focus_window());
    ui.global::<Companion>().invoke_open(route.into());
}

fn find(words: &str) -> Vec<LookupRow> {
    let found = pages::search(words, FOUND).into_iter();
    let rows = found.map(|found| LookupRow {
        label: found.name.into(),
        detail: found.detail.into(),
        icon: found.icon.into(),
        route: found.route.into(),
    });
    rows.collect()
}

fn page(route: &str) -> LookupPage {
    let Some(Route::Page(address)) = Route::parse(route) else {
        return LookupPage::default();
    };
    ask(|content, language| {
        let Some(hit) = content.library.page(language, &address) else {
            return LookupPage::default();
        };
        let facts = hit
            .page
            .facts()
            .take(FACTS)
            .map(|(label, words)| LookupFact {
                label: label.into(),
                words: styled(&pages::grouped(&markdown(words), language)),
            });
        let mut left: Vec<LookupFact> = facts.collect();
        // A few facts read better under each other.
        let right = match left.len() {
            0..=3 => Vec::new(),
            count => left.split_off(count.div_ceil(2)),
        };
        LookupPage {
            known: true,
            name: hit.page.name.as_str().into(),
            kind: hit.list.label.as_str().into(),
            icon: kind_icon(&hit.list.kind).into(),
            retired: hit.page.retired,
            intro: intro(hit.page).into(),
            left: model(left),
            right: model(right),
            more: hit.page.facts().count().saturating_sub(FACTS) as i32,
        }
    })
}

/// The start of a page's introduction, cut between two words.
fn intro(page: &Page) -> String {
    let whole = page.intro.join(" ");
    let Some((end, _)) = whole.char_indices().nth(INTRO) else {
        return whole;
    };
    let cut = whole[..end].rfind(' ').unwrap_or(end);
    format!("{}…", whole[..cut].trim_end_matches([',', '.', ';', ':']))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_shortcut_is_one_the_system_knows() {
        for keys in [
            "Alt+Space",
            "Ctrl+Shift+K",
            "Ctrl+PgDn",
            "Alt+/",
            "Ctrl+=",
            "F8",
            "Ctrl+Print Screen",
            "Alt+Up",
        ] {
            let chord = Chord::parse(keys).expect(keys);
            assert!(hotkey(&chord).is_ok(), "{keys}");
        }
    }
}
