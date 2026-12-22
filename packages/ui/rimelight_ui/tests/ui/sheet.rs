//! S8 Slideover interaction tests, driven by real key and pointer events through
//! `Window::dispatch_event`; the trigger and close clicks call the test form's hooks, as in `banner.rs`. Nothing is drawn; the testing
//! backend holds the window. One test function, because the testing backend is installed once per process.

use slint::ComponentHandle as _;
use slint::LogicalPosition;
use slint::SharedString;
use slint::platform::{Key, PointerEventButton, WindowEvent};

pub use rimelight_ui_test_slint::sheet::*;

// Slint runs `changed` handlers (here `opened` and `closed`, which count through `changed open`) on the next
// update, not inside the call that changes the property. Each step runs one before its counters are read.
fn settle() {
    slint::platform::update_timers_and_animations();
}

pub fn press_special<C: slint::ComponentHandle>(ui: &C, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    settle();
}

pub fn click_at<C: slint::ComponentHandle>(ui: &C, at: LogicalPosition) {
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Left,
    });
    settle();
}

pub fn sheet_focus_dismiss_placement_and_motion() {
    crate::support::init();

    // Right sheet on a desktop window: the trigger opens it, and Tab stays inside it (a Tab never closes it, and a
    // click on the page behind it never happens).
    let ui = SlideoverDesk::new().expect("create the desk");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the desk");
    ui.invoke_click_open();
    settle();
    assert!(ui.get_open(), "the trigger opens the sheet");
    assert_eq!(ui.get_opens(), 1);

    for _ in 0..12 {
        press_special(&ui, Key::Tab);
    }
    assert!(ui.get_open(), "Tab does not close the sheet");
    assert_eq!(
        ui.get_behind_clicks(),
        0,
        "Tab never reaches the page behind"
    );

    // Escape closes a dismissible sheet, and reports it once.
    press_special(&ui, Key::Escape);
    assert!(!ui.get_open(), "Escape closes a dismissible sheet");
    assert_eq!(ui.get_closes(), 1);

    // A scrim click (left of the side sheet) closes it; the page behind takes no click.
    ui.invoke_click_open();
    settle();
    click_at(&ui, LogicalPosition::new(20.0, 500.0));
    assert!(!ui.get_open(), "a scrim click closes a dismissible sheet");
    assert_eq!(
        ui.get_behind_clicks(),
        0,
        "the press did not reach the page behind"
    );

    // dismissible(false): Escape and a scrim click do nothing.
    ui.set_dismissible(false);
    ui.invoke_click_open();
    settle();
    press_special(&ui, Key::Escape);
    assert!(
        ui.get_open(),
        "Escape does not close a non-dismissible sheet"
    );
    click_at(&ui, LogicalPosition::new(20.0, 500.0));
    assert!(
        ui.get_open(),
        "a scrim click does not close a non-dismissible sheet"
    );
    ui.invoke_click_close();
    settle();
    assert!(
        !ui.get_open(),
        "the close control closes even when not dismissible"
    );
    ui.set_dismissible(true);

    // Left and bottom placements: a scrim click closes them.
    ui.set_side(SlideoverSide::Left);
    ui.invoke_click_open();
    settle();
    assert!(ui.get_open(), "a left sheet opens");
    click_at(&ui, LogicalPosition::new(600.0, 500.0));
    assert!(!ui.get_open(), "a scrim click closes a left sheet");

    ui.set_side(SlideoverSide::Bottom);
    ui.invoke_click_open();
    settle();
    assert!(ui.get_open(), "a bottom sheet opens");
    click_at(&ui, LogicalPosition::new(20.0, 20.0));
    assert!(!ui.get_open(), "a scrim click closes a bottom sheet");

    // Phone width: the right sheet opens in the 390 px window, and the close control closes it.
    let phone = SlideoverPhone::new().expect("create the phone");
    style::install_ui(&phone, |_| {});
    style::install_ui_strings(&phone, false);
    phone.show().expect("show the phone");
    phone.invoke_click_open();
    settle();
    assert!(phone.get_open());
    phone.invoke_click_close();
    settle();
    assert!(
        !phone.get_open(),
        "the close control closes the phone sheet"
    );
}
