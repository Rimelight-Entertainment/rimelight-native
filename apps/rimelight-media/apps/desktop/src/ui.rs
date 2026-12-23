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

/// The utility-language resolver on the generated `Ui`, `Router` and collection globals: `install_ui`, called once per
/// window. It also wires the rules of Menu and ContextMenu (`MenuNav`), Select (`SelectNav`) and ColorHex, so the app
/// does not call `wire_nav` itself. Media has no routes yet, so its `Router.navigate` is a no-op that logs once (see
/// `app::build`).
pub mod style {
    use super::*;
    rimelight_ui_kit::wire_ui!(
        Ui,
        UiState,
        UiEnv,
        BoxStyle,
        UiTextStyle,
        Router,
        CursorKind,
        TreeModel,
        TreeItem,
        TreeRowInfo,
        TableModel,
        TableDataRow,
        TableColumn,
        TableSort,
        TableColumnFilter,
        TableCellSpan,
        TableAggregation,
        RadioNav,
        RadioItem,
        InputDateModel,
        CalendarGridDay,
        InputTimeModel,
        LocaleSelectorModel,
        SelectItem,
        LocaleItem,
        CheckboxGroupModel,
        ListboxModel,
        ListItem,
        InputTagsModel,
        TagItem,
        InputPinModel,
        FileUploadModel,
        SidebarModel,
        SidebarItem,
        SidebarRowInfo,
        SidebarItemKind,
        InputMenuNav,
        VideoModel,
        SplitterModel,
        SplitterPanel,
        DateModel,
        PackageManagersModel,
        CalendarModel,
        CalendarDay,
        ChartModel,
        ChartDataPoint,
        MenuItem,
        MenuRow,
        MenuNav,
        MenuItemKind,
        CheckState,
        UiPalette,
        AccordionModel,
        SelectNav,
        ColorHex,
        FormValues,
        FormValue,
        ChatPromptModel,
        LayerStack
    );
    rimelight_ui_kit::wire_ui_strings!(UiStrings);
}

/// The Select helpers of the app. The Select rules (`SelectNav`) are wired by `style::install_ui`.
pub mod select {
    use super::SelectItem;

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
