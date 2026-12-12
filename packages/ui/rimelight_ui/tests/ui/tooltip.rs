//! Tooltip interaction tests, driven by real pointer events through `Window::dispatch_event` and
//! `i_slint_backend_testing::mock_elapsed_time` for the hover delay. Nothing is drawn; the testing backend holds the
//! window. One test function, because the testing backend is installed once per process.
//!
//! Not tested: keyboard focus. The Tooltip spec's trigger slot has no context, and Slint cannot read the focus of a
//! slotted trigger, so Tab focus does not show the tooltip (recorded in tooltip.slint and in the phase 5 report).

use i_slint_backend_testing::mock_elapsed_time;
use slint::ComponentHandle as _;
use slint::LogicalPosition;
use slint::platform::WindowEvent;

pub use rimelight_ui_test_slint::tooltip::*;

/// A point on the first trigger (the "Add" button). The form lays its buttons out from the top-left corner with no
/// padding, so this point is inside that button without looking it up.
fn add_button_point() -> LogicalPosition {
    LogicalPosition::new(10.0, 10.0)
}

pub fn tooltip_shows_on_hover_and_hides_on_leave_and_ignores_empty_body() {
    crate::support::init();
    let ui = TipForm::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the form");

    // Nothing shown before any pointer movement.
    assert!(!ui.get_add_shown(), "no tooltip before hover");

    // Pointer hover: the tooltip waits for the hover delay (Tokens.motion-slow, 320 ms).
    let pointer_at = add_button_point();
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: pointer_at,
    });
    mock_elapsed_time(std::time::Duration::from_millis(100));
    assert!(
        !ui.get_add_shown(),
        "a passing pointer does not show the tooltip before the delay"
    );
    mock_elapsed_time(std::time::Duration::from_millis(400));
    assert!(
        ui.get_add_shown(),
        "a resting pointer shows the tooltip after the delay"
    );

    // Pointer leave hides it at once.
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(-5.0, -5.0),
    });
    assert!(!ui.get_add_shown(), "pointer leave hides the tooltip");

    // An empty body never shows, even when hovered.
    assert!(!ui.get_other_shown(), "an empty tooltip never shows");
}
