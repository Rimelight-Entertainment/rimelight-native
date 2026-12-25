//! Generated Slint windows for the `ui` test binary of rimelight_ui, from the files in
//! `crates/rimelight_ui/tests/ui/markup/`. Test-only: nothing else depends on this crate, and nothing in it is shipped.

#[allow(unsafe_code)]
mod windows {
    include!(concat!(env!("OUT_DIR"), "/windows.rs"));
}
pub use windows::*;

/// The resolver of the `Ui` global. A test calls `style::install_ui(&ui, |_| {})` and
/// `style::install_ui_strings(&ui, false)` right after `new()`, as an app does. Without it `Ui.box` returns an all-zero
/// style: zero size and not visible.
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
