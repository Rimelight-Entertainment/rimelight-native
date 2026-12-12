//! Theme setters for the shell window, from rimelight-rs's shared rules (`rimelight_ui_kit::theme`). Expanded here
//! because the macro names this crate's generated types (the pattern of rimelight-space `crates/space_ui/src/slint_ui/glue.rs`).

use crate::generated::{AppWindow, ThemeChoice, Tokens};

rimelight_ui_kit::wire_theme!(AppWindow, Tokens, ThemeChoice);

/// The utility-language resolver on the generated `Ui` and `Router` globals: `install_ui`, called once per window.
pub mod style {
    use crate::generated::{
        BoxStyle, CursorKind, Router, Ui, UiEnv, UiState, UiStrings, UiTextStyle,
    };
    rimelight_ui_kit::wire_ui!(
        Ui,
        UiState,
        UiEnv,
        BoxStyle,
        UiTextStyle,
        Router,
        CursorKind
    );
    rimelight_ui_kit::wire_ui_strings!(UiStrings);
}
