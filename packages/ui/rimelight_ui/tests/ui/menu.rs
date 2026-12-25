//! S7 Menu interaction tests, driven by real key and pointer events through
//! `Window::dispatch_event`, and the trigger click and the row clicks through the form's `click-*` hooks, as in
//! `popover.rs`. Nothing is drawn; the testing backend holds the window. One test function, because the testing backend
//! is installed once per process.

use slint::ComponentHandle as _;
use slint::LogicalPosition;
use slint::SharedString;
use slint::platform::{Key, PointerEventButton, WindowEvent};

pub use rimelight_ui_test_slint::*;

pub fn press_special<C: slint::ComponentHandle>(ui: &C, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

pub fn click_outside<C: slint::ComponentHandle>(ui: &C) {
    let at = LogicalPosition::new(400.0, 400.0);
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Left,
    });
}

pub fn menu_with_real_key_and_pointer_events() {
    crate::support::init();
    let ui = MenuForm::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the form");

    assert!(!ui.get_open(), "the menu starts closed");

    // A click on the trigger opens it, with the first selectable row highlighted: Undo (row 0) is disabled, so New (row 1) is.
    ui.invoke_click_trigger();
    crate::support::settle();
    assert!(ui.get_open(), "a click on the trigger opens the menu");
    assert_eq!(
        ui.get_highlight(),
        1,
        "the first press lands on New, not the disabled Undo"
    );
    assert!(
        !ui.get_trigger_focused(),
        "focus moved into the menu on open"
    );

    // Down skips the rule and the heading and lands on Word wrap; Up goes back.
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    assert_eq!(
        ui.get_highlight(),
        4,
        "Down skips the separator and the heading"
    );
    press_special(&ui, Key::UpArrow);
    crate::support::settle();
    assert_eq!(ui.get_highlight(), 1, "Up goes back to New");

    // Down and Enter choose Word wrap, once, and close the menu.
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    press_special(&ui, Key::Return);
    crate::support::settle();
    assert_eq!(ui.get_fired(), 1, "Enter fires the selection once");
    assert_eq!(
        ui.get_last_id().as_str(),
        "wrap",
        "the chosen id is the highlighted row's"
    );
    assert!(!ui.get_open(), "choosing an item closes the menu");
    assert!(
        ui.get_trigger_focused(),
        "focus returns to the trigger on close"
    );

    // Space on the trigger opens it again (the keyboard route); Down on the trigger also opens it.
    press_special(&ui, Key::Space);
    crate::support::settle();
    assert!(ui.get_open(), "Space on the focused trigger opens the menu");
    press_special(&ui, Key::Escape);
    crate::support::settle();
    assert!(!ui.get_open(), "Escape closes the menu");
    assert!(
        ui.get_trigger_focused(),
        "focus returns to the trigger after Escape"
    );
    assert_eq!(ui.get_fired(), 1, "Escape fires nothing");
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    assert!(ui.get_open(), "Down on the focused trigger opens the menu");
    press_special(&ui, Key::Escape);
    crate::support::settle();
    assert!(!ui.get_open());

    // A disabled row is never chosen by a click.
    ui.invoke_click_trigger();
    crate::support::settle();
    assert!(ui.get_open());
    // Item 0 is Undo, which is disabled.
    ui.invoke_click_item(0);
    crate::support::settle();
    assert_eq!(ui.get_fired(), 1, "a disabled row does not fire");
    assert!(ui.get_open(), "a disabled row does not close the menu");
    press_special(&ui, Key::Escape);
    crate::support::settle();
    assert!(!ui.get_open());

    // Submenu: Down to More, Right opens it and highlights its first child (Duplicate). Down skips the disabled Print.
    ui.invoke_click_trigger();
    crate::support::settle();
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    assert_eq!(ui.get_highlight(), 5, "More is highlighted");
    press_special(&ui, Key::RightArrow);
    crate::support::settle();
    assert_eq!(
        ui.get_expanded().as_str(),
        "more",
        "Right opens the submenu"
    );
    assert_eq!(
        ui.get_highlight(),
        6,
        "Right highlights the first child, Duplicate"
    );
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    assert_eq!(
        ui.get_highlight(),
        8,
        "Down skips the disabled child Print and lands on Delete"
    );
    press_special(&ui, Key::UpArrow);
    crate::support::settle();
    assert_eq!(ui.get_highlight(), 6, "Up goes back to Duplicate");

    // Left on a child closes the submenu and highlights More.
    press_special(&ui, Key::LeftArrow);
    crate::support::settle();
    assert_eq!(ui.get_expanded().as_str(), "", "Left closes the submenu");
    assert_eq!(ui.get_highlight(), 5, "and highlights More");
    assert!(ui.get_open(), "closing a submenu keeps the menu open");

    // Enter on More toggles it open; Escape closes the submenu first, and the menu stays open.
    press_special(&ui, Key::Return);
    crate::support::settle();
    assert_eq!(
        ui.get_expanded().as_str(),
        "more",
        "Enter on More expands it"
    );
    press_special(&ui, Key::Escape);
    crate::support::settle();
    assert_eq!(
        ui.get_expanded().as_str(),
        "",
        "Escape closes the open submenu"
    );
    assert!(ui.get_open(), "Escape on a submenu does not close the menu");
    assert_eq!(ui.get_fired(), 1, "submenu toggles fire nothing");

    // Right then Enter on the child Duplicate fires it once.
    press_special(&ui, Key::RightArrow);
    crate::support::settle();
    press_special(&ui, Key::Return);
    crate::support::settle();
    assert_eq!(ui.get_fired(), 2, "Enter on the child fires it once");
    assert_eq!(ui.get_last_id().as_str(), "dup");
    assert!(!ui.get_open(), "choosing a child closes the menu");

    // Escape with the menu closed leaves it closed. Outside click closes an open menu.
    ui.invoke_click_trigger();
    crate::support::settle();
    assert!(ui.get_open());
    click_outside(&ui);
    crate::support::settle();
    assert!(!ui.get_open(), "an outside click closes the menu");

    // Rust opens the same menu.
    ui.invoke_open_menu();
    crate::support::settle();
    assert!(ui.get_open(), "open from Rust opens the menu");
    assert_eq!(
        ui.get_highlight(),
        1,
        "and highlights the first selectable row"
    );
    // The keys reach the list without a click: Down moves the highlight.
    press_special(&ui, Key::DownArrow);
    crate::support::settle();
    assert_eq!(
        ui.get_highlight(),
        4,
        "the keyboard focus is in the list after a Rust open"
    );
    press_special(&ui, Key::Escape);
    crate::support::settle();
    assert!(!ui.get_open());
}

/// The keys of the command palette, pressed right after it opens: the search field has the cursor, and the arrows, Return
/// and Escape still work the list.
pub fn command_palette_types_moves_picks_and_closes() {
    crate::support::init();
    let ui = PaletteForm::new().expect("create the palette form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the palette form");

    ui.set_open(true);
    crate::support::settle();
    let list_height: f32 = ui.get_list_height();
    assert!(
        list_height >= 3.0 * 34.0,
        "the list shows at least three rows, got {list_height}px"
    );

    for letter in ["o", "p"] {
        let text: SharedString = letter.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    assert_eq!(ui.get_query(), "op", "typing goes to the search field");

    press_special(&ui, Key::DownArrow);
    press_special(&ui, Key::DownArrow);
    press_special(&ui, Key::UpArrow);
    press_special(&ui, Key::Return);
    assert_eq!(
        ui.get_picked(),
        "b",
        "Down skips the disabled row, Up goes back over it, and Return picks the second row"
    );
    assert_eq!(ui.get_closes(), 1, "a pick closes the palette once");

    ui.set_open(true);
    crate::support::settle();
    press_special(&ui, Key::Escape);
    assert_eq!(ui.get_closes(), 2, "Escape closes it once");
    assert_eq!(ui.get_picked(), "b", "Escape picks nothing");
}
