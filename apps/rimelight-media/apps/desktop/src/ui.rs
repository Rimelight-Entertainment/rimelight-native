//! The Slint screens (ui/app.slint), compiled by build.rs. Slint's generated code uses unsafe internally.
#![allow(unsafe_code)]
#![allow(clippy::all)]

slint::include_modules!();

/// The theme setters from rimelight_ui_kit (set_mode, is_dark, set_reduced_motion, set_text_scale) for the shared Tokens
/// global. Only set_mode is called today; the others stay available with the same wiring.
#[allow(dead_code)]
pub mod theme {
    rimelight_ui_kit::wire_theme!(super::AppWindow, super::Tokens, super::ThemeChoice);
}

/// The utility-language resolver on the generated `Ui` and `Router` globals: `install_ui`, called once per window. Media has
/// no routes yet, so its `Router.navigate` is a no-op that logs once (see `app::build`).
pub mod style {
    use super::*;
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

/// The menu rules on the generated `MenuNav`: `wire_nav` answers the row and height callbacks every menu (the help menu, context
/// menus, dropdown menus) reads, so call it once per window. Without it a menu opens as a thin empty strip.
pub mod menu {
    use super::{CheckState, MenuItem, MenuItemKind, MenuNav, MenuRow, UiPalette};
    rimelight_ui_kit::wire_menu!(
        MenuItem,
        MenuRow,
        MenuNav,
        MenuItemKind,
        CheckState,
        UiPalette
    );
}

/// The Select rules on the generated `SelectItem` and `SelectNav`: `wire_nav` answers the label, key and filter callbacks of
/// every Select in the window (call it once per window).
pub mod select {
    use super::{SelectItem, SelectNav};
    rimelight_ui_kit::wire_select!(SelectItem, SelectNav);

    /// A model of Select items from plain names: each item's value is its index, so the page keeps an index.
    pub fn from_names<I, S>(names: I) -> slint::ModelRc<SelectItem>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let items: Vec<SelectItem> = names
            .into_iter()
            .enumerate()
            .map(|(i, name)| SelectItem {
                value: i.to_string().into(),
                label: name.as_ref().into(),
                ..Default::default()
            })
            .collect();
        slint::ModelRc::new(slint::VecModel::from(items))
    }
}
