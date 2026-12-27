//! The Slint screens (ui/app.slint), compiled by build.rs. Slint's generated code uses unsafe internally.
#![allow(unsafe_code)]
#![allow(clippy::all)]

slint::include_modules!();

/// Getters and setters for one file's row in the window's lists, so the code of a file reads and writes it as it would a
/// global. `$list` is the global's list, `get` or `set` says which one is made, and `$field` is the row's field. Setting the
/// value it has changes nothing.
macro_rules! row_fields {
    (@get $list:ident $name:ident $field:ident $ty:ty) => {
        fn $name(&self) -> $ty {
            self.all.$list().row_data(self.slot).unwrap_or_default().$field
        }
    };
    (@set $list:ident $name:ident $field:ident $ty:ty) => {
        fn $name(&self, value: $ty) {
            let rows = self.all.$list();
            if let Some(mut row) = rows.row_data(self.slot)
                && row.$field != value
            {
                row.$field = value;
                rows.set_row_data(self.slot, row);
            }
        }
    };
    ($list:ident: $($kind:ident $name:ident $field:ident: $ty:ty;)+) => {
        $($crate::ui::row_fields!(@$kind $list $name $field $ty);)+
    };
}
pub(crate) use row_fields;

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
