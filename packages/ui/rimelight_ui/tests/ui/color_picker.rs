//! The ColorPicker's Hex field parses its text through the `ColorHex` global. This window is not installed with
//! `style::install_ui`, so the test sets the `parse-hex` callback itself (the same `parse_colour` that `wire_ui!` binds)
//! and checks the parser behind it.

use rimelight_ui_kit::color;
use slint::ComponentHandle as _;

pub use rimelight_ui_test_slint::color_picker::*;

pub fn color_picker_hex_callback_is_wired_to_the_parser() {
    crate::support::init();

    let ui = PickerWindow::new().expect("picker window");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.global::<ColorHex>()
        .on_parse_hex(|text| color::parse_colour(text.as_str()));

    let ok = ui.global::<ColorHex>().invoke_parse_hex("#0f0".into());
    assert_eq!(
        (ok.red(), ok.green(), ok.blue(), ok.alpha()),
        (0x00, 0xFF, 0x00, 0xFF)
    );

    let refused = ui.global::<ColorHex>().invoke_parse_hex("#12345".into());
    assert_eq!(refused.alpha(), 0);
    assert_eq!(ui.get_changes(), 0);
}
