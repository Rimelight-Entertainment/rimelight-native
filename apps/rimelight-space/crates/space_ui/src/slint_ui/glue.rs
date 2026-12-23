//! Space's wiring of the shared rules in `rimelight_ui_kit` to the Slint types this crate generates. Each module here
//! expands one of the kit's `wire_*!` macros in this crate, where the generated types are in scope, so the kit never
//! names them (rimelight-rs AGENTS.md, layering 2). The shared gallery in rimelight-rs has its own wiring of the kit's
//! rules; these modules are Space's, used by the app windows only.
//!
//! Callers use the emitted functions by path, for example `glue::style::select_rules::wire_nav(&ui.global::<SelectNav>())`.

/// The theme setters on the generated `Tokens` global of the root window: `set_mode`, `is_dark`, `set_reduced_motion`
/// and `set_text_scale`.
pub mod theme {
    use crate::slint_ui::{AppWindow, ThemeChoice, Tokens};
    rimelight_ui_kit::wire_theme!(AppWindow, Tokens, ThemeChoice);
}

/// The utility-language resolver on the generated `Ui` and `Router` globals, and every model the kit's rules read
/// (Tree, Table, Select, Menu, ColorHex, Accordion, Splitter, Sidebar and the form controls): `install_ui`, called once per
/// window. The `*_rules` modules it emits (`menu_rules`, `select_rules`, `color_rules`) hold the Menu, Select and ColorHex
/// callbacks, so a window wires them through this module too.
pub mod style {
    use crate::slint_ui::{
        AccordionModel, BoxStyle, CalendarDay, CalendarGridDay, CalendarModel, ChartDataPoint,
        ChartModel, ChatPromptModel, CheckState, CheckboxGroupModel, ColorHex, CursorKind,
        DateModel, FileUploadModel, FormValue, FormValues, InputDateModel, InputMenuNav,
        InputPinModel, InputTagsModel, InputTimeModel, LayerStack, ListItem, ListboxModel,
        LocaleItem, LocaleSelectorModel, MenuItem, MenuItemKind, MenuNav, MenuRow,
        PackageManagersModel, RadioItem, RadioNav, Router, SelectItem, SelectNav, SidebarItem,
        SidebarItemKind, SidebarModel, SidebarRowInfo, SplitterModel, SplitterPanel,
        TableAggregation, TableCellSpan, TableColumn, TableColumnFilter, TableDataRow, TableModel,
        TableSort, TagItem, TreeItem, TreeModel, TreeRowInfo, Ui, UiEnv, UiPalette, UiState,
        UiStrings, UiTextStyle, VideoModel,
    };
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

impl From<crate::theme::ThemeMode> for rimelight_ui_kit::theme::Mode {
    /// Space's user choice (`crate::theme::ThemeMode`) as the kit's mode. `System` keeps following the OS.
    fn from(mode: crate::theme::ThemeMode) -> Self {
        match mode {
            crate::theme::ThemeMode::Light => Self::Light,
            crate::theme::ThemeMode::Dark => Self::Dark,
            crate::theme::ThemeMode::System => Self::System,
        }
    }
}
pub mod calendar {
    use crate::slint_ui::CalendarGridDay;
    space_page_kit::calendar_glue!(CalendarGridDay);
}
