//! Theme setters for the shell window, from rimelight-rs's shared rules (`rimelight_ui_kit::theme`). Expanded here
//! because the macro names this crate's generated types (the pattern of rimelight-space `crates/space_ui/src/slint_ui/glue.rs`).

use crate::generated::{AppWindow, ThemeChoice, Tokens};

rimelight_ui_kit::wire_theme!(AppWindow, Tokens, ThemeChoice);

/// The utility-language resolver on the generated `Ui` and `Router` globals: `install_ui`, called once per window.
pub mod style {
    use crate::generated::{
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
