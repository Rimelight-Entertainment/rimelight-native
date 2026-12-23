//! S3 action components: Button, IconButton, FieldGroup (of Buttons) and Link, driven by real key events
//! (`WindowEvent::KeyPressed` and `KeyReleased` through `Window::dispatch_event`) and real pointer clicks
//! (the form's `click-*` hooks, which run the action a pointer click runs), on the testing backend. The same paths as
//! `tests/ui/keyboard.rs`.
//!
//! Checks the interaction rules of the Button, IconButton, FieldGroup and Link:
//! click fires; disabled and loading do not; Tab reaches a button and Enter and Space activate it; a disabled button
//! is skipped by Tab; an icon button exposes its label; a field group button click and Enter; a link click and Enter.
//!
//! One test function, because the testing backend can be installed once per process.

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;
use slint::SharedString;
use slint::platform::{Key, WindowEvent};

pub use rimelight_ui_test_slint::actions::*;

/// One key press and release, as an OS key event would deliver them.
fn press(ui: &impl ComponentHandle, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

pub fn action_components_click_keys_and_labels() {
    crate::support::init();
    let ui = ActionsForm::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the form");

    // Pointer: a click fires the enabled button. Disabled and loading do not fire.
    ui.invoke_click_save();
    assert_eq!(ui.get_save_clicks(), 1, "a click fires the button");
    ui.invoke_click_disabled();
    assert_eq!(
        ui.get_disabled_clicks(),
        0,
        "a disabled button ignores clicks"
    );
    ui.invoke_click_loading();
    assert_eq!(
        ui.get_loading_clicks(),
        0,
        "a loading button ignores clicks"
    );

    // A pointer click does not move keyboard focus (focus-on-click is false), so no focus ring is drawn for it.
    assert!(
        !ui.get_save_focused(),
        "a click must not give the focus ring"
    );

    // Icon button: exposes its label and its role to accessibility.
    // The label is read from the property (the accessibility role is not readable without the element lookup).
    assert_eq!(
        ui.get_aria_label().as_str(),
        "Close",
        "the icon button exposes its label"
    );

    // Keyboard: the window has no focus until Tab. Tab reaches the first button, Enter activates it.
    press(&ui, Key::Tab);
    assert!(ui.get_save_focused(), "Tab reaches the first button");
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_save_clicks(),
        2,
        "Enter activates the focused button"
    );
    press(&ui, Key::Space);
    assert_eq!(
        ui.get_save_clicks(),
        3,
        "Space activates the focused button"
    );

    // Disabled and loading buttons leave the tab order (the spec): Tab skips both and lands on the icon button.
    press(&ui, Key::Tab);
    assert!(!ui.get_save_focused());
    assert_eq!(ui.get_loading_clicks(), 0, "Tab skipped the loading button");
    assert_eq!(
        ui.get_disabled_clicks(),
        0,
        "Tab skipped the disabled button"
    );

    // The icon button takes Tab focus and Space activates it.
    press(&ui, Key::Space);
    assert_eq!(ui.get_close_clicks(), 1, "Space activates the icon button");

    // Field group of Buttons: one tab stop per button. Enter chooses Day, Tab to Week, Space chooses Week.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(ui.get_group_last(), 0, "Enter on the first segment");
    press(&ui, Key::Tab);
    press(&ui, Key::Space);
    assert_eq!(ui.get_group_last(), 1, "Space on the second segment");
    assert_eq!(ui.get_group_clicks(), 2);
    // A pointer click on the Month segment is a segment click with index 2.
    ui.invoke_click_month();
    assert_eq!(ui.get_group_last(), 2, "a click on the third segment");

    // Link: focus is still on Week (the pointer click on Month did not move it), so Tab goes to Month, then to the link.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(ui.get_link_clicks(), 1, "Enter activates the link");
    press(&ui, Key::Space);
    assert_eq!(ui.get_link_clicks(), 2, "Space activates the link");
    ui.invoke_click_link();
    assert_eq!(ui.get_link_clicks(), 3, "a click activates the link");
}

pub fn links_menus_and_navigation_panels() {
    crate::support::init();
    let ui = NavForm::new().expect("create NavForm");
    let routed = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen = routed.clone();
    style::install_ui(&ui, move |href| seen.borrow_mut().push(href.to_owned()));
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the form");

    // A link item routes its address and selects nothing.
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(routed.borrow().as_slice(), ["/docs"]);
    assert_eq!(ui.get_chosen().as_str(), "");

    // An item with a menu opens it, and the chosen row is reported.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    crate::support::settle();
    press(&ui, Key::Return);
    crate::support::settle();
    assert_eq!(ui.get_chosen().as_str(), "export");

    // A panel-key item shows the caller's children inline, which makes a vertical menu taller.
    let closed = ui.get_menu_height();
    ui.invoke_open_item(0);
    crate::support::settle();
    ui.window().take_snapshot().expect("draw a frame");
    assert_eq!(ui.get_open_panel().as_str(), "store");
    assert!(
        ui.get_menu_height() >= closed + 120.0,
        "the panel is inline: {closed} then {}",
        ui.get_menu_height()
    );

    // An item with children shows the built-in panel, with no panel key.
    ui.invoke_open_item(1);
    crate::support::settle();
    ui.window().take_snapshot().expect("draw a frame");
    assert_eq!(ui.get_open_panel().as_str(), "");
    assert!(ui.get_menu_height() > closed, "the links are inline");

    ui.invoke_close_item();
    crate::support::settle();
    assert_eq!(ui.get_menu_height(), closed);
}
