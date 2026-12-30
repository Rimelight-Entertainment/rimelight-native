//! What each window of the app needs from the shared design system: the theme setters (`rimelight_ui_kit::theme`), and the
//! utility-language resolver on the generated `Ui` and `Router` globals (`install_ui`, called once per window). The macros name a
//! window's own generated types, so they are expanded for each window.

macro_rules! window {
    ($name:ident, $types:ident, $window:ident) => {
        pub mod $name {
            use $types::{
                AccordionModel, BoxStyle, CalendarDay, CalendarGridDay, CalendarModel,
                ChartDataPoint, ChartModel, ChatPromptModel, CheckState, CheckboxGroupModel,
                ColorHex, CursorKind, DateModel, FileUploadModel, FormValue, FormValues,
                InputDateModel, InputMenuNav, InputPinModel, InputTagsModel, InputTimeModel,
                LayerStack, ListItem, ListboxModel, LocaleItem, LocaleSelectorModel, MenuItem,
                MenuItemKind, MenuNav, MenuRow, PackageManagersModel, RadioItem, RadioNav, Router,
                SelectItem, SelectNav, SidebarItem, SidebarItemKind, SidebarModel, SidebarRowInfo,
                SplitterModel, SplitterPanel, TableAggregation, TableCellSpan, TableColumn,
                TableColumnFilter, TableDataRow, TableModel, TableSort, TagItem, ThemeChoice,
                Tokens, TreeItem, TreeModel, TreeRowInfo, Ui, UiEnv, UiPalette, UiState, UiStrings,
                UiTextStyle, VideoModel, $window,
            };
            rimelight_ui_kit::wire_theme!($window, Tokens, ThemeChoice);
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
    };
}

window!(app, companion_ui_slint, AppWindow);
window!(lookup, companion_overlay_slint, LookupWindow);
window!(tree, companion_tree_slint, TreeWindow);
