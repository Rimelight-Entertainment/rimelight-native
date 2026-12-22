//! Placement check: an upward-opening Popover. The trigger sits low in a 400 px window and the panel (5 rows of 28 px) has no
//! room below it, so the panel flips above. The window's viewport comes from `Ui` (the app sets it the same way). The test
//! checks the panel opens and stays open; the flip itself is drawn inside the component and has no readout here.

use slint::ComponentHandle as _;

pub use rimelight_ui_test_slint::popover_place::*;

pub fn popover_upward_placement_diagnostic() {
    crate::support::init();
    let form = PlaceForm::new().expect("place form builds");
    style::install_ui(&form, |_| {});
    style::install_ui_strings(&form, false);
    form.global::<Ui>().set_viewport_width(400.0);
    form.global::<Ui>().set_viewport_height(400.0);
    form.show().expect("show the form");
    form.invoke_open_pop();
    for _ in 0..4 {
        slint::platform::update_timers_and_animations();
    }
    assert!(form.get_is_open(), "the popover opens");
    for _ in 0..4 {
        slint::platform::update_timers_and_animations();
    }
    assert!(
        form.get_is_open(),
        "the popover stays open after the first frames"
    );
}
