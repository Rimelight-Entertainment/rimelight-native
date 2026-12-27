//! Wires the `Ui` and `Router` globals of `rimelight_ui/ui/ui.slint` to the plain resolver in [`crate::ui`]. The app
//! expands [`wire_ui!`] in its own crate, where the generated `Ui`, `UiState`, `UiEnv`, `BoxStyle`, `UiTextStyle` and
//! `Router` types are in scope. This module names no generated type.
//!
//! The builtin enums of the markup (`LayoutAlignment`, `TextWrap`, `TextOverflow`, `TextHorizontalAlignment`) are not
//! public in `slint::language` (their `enum` declarations are private in `i_slint_common`), so the expansion names them
//! through `slint::private_unstable_api::re_exports`, the same path the Slint code generator uses for them.

/// Emits `install_ui`, which sets the `Ui.box`, `Ui.text` and `Router.navigate` callbacks of one window, and writes the
/// window's width to `Ui.viewport-width` (for `sm:` to `xl:`).
///
/// Arguments, in order: the generated `Ui` global, `UiState`, `UiEnv`, `BoxStyle`, `UiTextStyle`, `Router` global and
/// `CursorKind`. Each is a plain name in scope where the macro is expanded (the fragments are idents, so a `$name::Variant`
/// path works in the expansion). The `UiEnv` fields that come from the theme (`dark`, `zoom`, `text-scale`,
/// `reduced-motion`) are read by the markup from `Tokens`, so an app sets them through its existing `Tokens` setters.
///
/// The expansion adds:
///
/// - `install_ui<'a, C>(component: &'a C, navigate: impl Fn(&str) + 'static)`: `C` is the window type. It sets
///   `Ui.viewport-width` from the window's logical width, `Ui.box` and `Ui.text` to the resolver
///   ([`crate::ui::resolve_box`] and [`crate::ui::resolve_text`]) and `Router.navigate` to `navigate`. Call it once per
///   window, after the window is created. A resize does not update `viewport-width`: the window's markup must bind it.
///
/// ```ignore
/// slint::include_modules!();
///
/// pub mod style {
///     use super::*;
///     rimelight_ui_kit::wire_ui!(Ui, UiState, UiEnv, BoxStyle, UiTextStyle, Router, CursorKind, TreeModel, TreeItem, TreeRowInfo, TableModel, TableDataRow, TableColumn, TableSort, TableColumnFilter, TableCellSpan, TableAggregation, RadioNav, RadioItem, InputDateModel, CalendarGridDay, InputTimeModel, LocaleSelectorModel, SelectItem, LocaleItem, CheckboxGroupModel, ListboxModel, ListItem, InputTagsModel, TagItem, InputPinModel, FileUploadModel, SidebarModel, SidebarItem, SidebarRowInfo, SidebarItemKind, InputMenuNav, VideoModel, SplitterModel, SplitterPanel, DateModel, PackageManagersModel, CalendarModel, CalendarDay, ChartModel, ChartDataPoint, MenuItem, MenuRow, MenuNav, MenuItemKind, CheckState, UiPalette, AccordionModel, SelectNav, ColorHex, FormValues, FormValue, ChatPromptModel, LayerStack);
/// }
///
/// fn main() -> Result<(), slint::PlatformError> {
///     let window = MainWindow::new()?;
///     style::install_ui(&window, |href| println!("navigate: {href}"));
///     window.run()
/// }
/// ```
#[macro_export]
macro_rules! wire_ui {
    ($ui:ident, $state:ident, $env:ident, $box_style:ident, $text_style:ident, $router:ident, $cursor:ident, $tree_model:ident, $tree_item:ident, $tree_row:ident, $table_model:ident, $table_row:ident, $table_column:ident, $table_sort:ident, $column_filter:ident, $cell_span:ident, $table_aggregation:ident, $radio_nav:ident, $radio_item:ident, $date_model:ident, $calendar_day:ident, $time_model:ident, $locale_model:ident, $select_item:ident, $locale_item:ident, $cg_model:ident, $list_model:ident, $list_item:ident, $tags_model:ident, $tag_item:ident, $pin_model:ident, $file_model:ident, $sidebar_model:ident, $sidebar_item:ident, $sidebar_row:ident, $sidebar_kind:ident, $input_menu_nav:ident, $video_model:ident, $splitter_model:ident, $splitter_panel:ident, $date_text_model:ident, $pm_model:ident, $calendar_model:ident, $calendar_cell:ident, $chart_model:ident, $chart_point:ident, $menu_item:ident, $menu_row:ident, $menu_nav:ident, $menu_kind:ident, $check_state:ident, $ui_palette:ident, $accordion_model:ident, $select_nav:ident, $color_hex:ident, $form_values:ident, $form_value:ident, $chat_prompt_model:ident, $layer_stack:ident $(,)?) => {
        /// Sets `Ui.viewport-width`, `Ui.box`, `Ui.text` (the resolver), `Router.navigate` (`navigate`) and the `TreeModel`
        /// callbacks (`rows`, `toggled`, `avatar-image`) on the window `component`.
        pub fn install_ui<'a, C>(component: &'a C, navigate: impl Fn(&str) + 'static)
        where
            C: ::slint::ComponentHandle + 'static,
            $ui<'a>: ::slint::Global<'a, C>,
            $router<'a>: ::slint::Global<'a, C>,
            $tree_model<'a>: ::slint::Global<'a, C>,
            $table_model<'a>: ::slint::Global<'a, C>,
            $radio_nav<'a>: ::slint::Global<'a, C>,
            $date_model<'a>: ::slint::Global<'a, C>,
            $time_model<'a>: ::slint::Global<'a, C>,
            $locale_model<'a>: ::slint::Global<'a, C>,
            $cg_model<'a>: ::slint::Global<'a, C>,
            $list_model<'a>: ::slint::Global<'a, C>,
            $tags_model<'a>: ::slint::Global<'a, C>,
            $pin_model<'a>: ::slint::Global<'a, C>,
            $file_model<'a>: ::slint::Global<'a, C>,
            $sidebar_model<'a>: ::slint::Global<'a, C>,
            $input_menu_nav<'a>: ::slint::Global<'a, C>,
            $video_model<'a>: ::slint::Global<'a, C>,
            $splitter_model<'a>: ::slint::Global<'a, C>,
            $date_text_model<'a>: ::slint::Global<'a, C>,
            $pm_model<'a>: ::slint::Global<'a, C>,
            $chart_model<'a>: ::slint::Global<'a, C>,
            $calendar_model<'a>: ::slint::Global<'a, C>,
            $menu_nav<'a>: ::slint::Global<'a, C>,
            $select_nav<'a>: ::slint::Global<'a, C>,
            $color_hex<'a>: ::slint::Global<'a, C>,
            $accordion_model<'a>: ::slint::Global<'a, C>,
            $form_values<'a>: ::slint::Global<'a, C>,
            $chat_prompt_model<'a>: ::slint::Global<'a, C>,
            for<'b> $layer_stack<'b>: ::slint::Global<'b, C>,
        {
            let window = ::slint::ComponentHandle::window(component);
            let size = window.size().to_logical(window.scale_factor());
            let ui = <$ui<'a> as ::slint::Global<'a, C>>::get(component);
            ui.set_viewport_width(size.width);
            ui.set_viewport_height(size.height);
            ui.on_box(
                |component: ::slint::SharedString,
                 slot: ::slint::SharedString,
                 variants: ::slint::SharedString,
                 extra: ::slint::SharedString,
                 state: $state,
                 root: $state,
                 env: $env| {
                    let style = $crate::ui::resolve_box(
                        component.as_str(),
                        slot.as_str(),
                        variants.as_str(),
                        extra.as_str(),
                        &__ui_wire_state(&state),
                        &__ui_wire_state(&root),
                        &__ui_wire_env(&env),
                    );
                    __ui_wire_box(style)
                },
            );
            ui.on_text(
                |component: ::slint::SharedString,
                 slot: ::slint::SharedString,
                 variants: ::slint::SharedString,
                 extra: ::slint::SharedString,
                 state: $state,
                 root: $state,
                 env: $env| {
                    let style = $crate::ui::resolve_text(
                        component.as_str(),
                        slot.as_str(),
                        variants.as_str(),
                        extra.as_str(),
                        &__ui_wire_state(&state),
                        &__ui_wire_state(&root),
                        &__ui_wire_env(&env),
                    );
                    __ui_wire_text(style)
                },
            );
            let router = <$router<'a> as ::slint::Global<'a, C>>::get(component);
            router.on_navigate(move |href: ::slint::SharedString| navigate(href.as_str()));
            router.on_is_external(|href: ::slint::SharedString| {
                $crate::link::is_external(href.as_str())
            });
            router.on_has_children(|items, id: ::slint::SharedString| {
                use ::slint::Model;
                items.iter().any(|item| item.parent == id)
            });
            let tree = <$tree_model<'a> as ::slint::Global<'a, C>>::get(component);
            tree.on_rows(
                |items: ::slint::ModelRc<$tree_item>,
                 expanded: ::slint::ModelRc<::slint::SharedString>| {
                    use ::slint::Model;
                    let open: Vec<::slint::SharedString> = expanded.iter().collect();
                    let flat: Vec<$crate::tree::FlatNode> = items
                        .iter()
                        .map(|item| $crate::tree::FlatNode {
                            depth: item.depth.max(0) as usize,
                            expanded: open.iter().any(|e| e.as_str() == item.id.as_str()),
                            has_children: item.has_children,
                        })
                        .collect();
                    let rows: Vec<$tree_row> = $crate::tree::visible_rows(&flat)
                        .into_iter()
                        .map(|r| $tree_row {
                            node: r.node as i32,
                            depth: r.depth as i32,
                            has_children: r.has_children,
                            expanded: r.expanded,
                            parent_row: r.parent_row.map_or(-1, |p| p as i32),
                        })
                        .collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(rows))
                },
            );
            tree.on_toggled(
                |expanded: ::slint::ModelRc<::slint::SharedString>, id: ::slint::SharedString| {
                    use ::slint::Model;
                    let list: Vec<::slint::SharedString> = expanded.iter().collect();
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::tree::toggled(
                        &list,
                        id.as_str(),
                    )))
                },
            );
            tree.on_avatar_image(|src: ::slint::SharedString| {
                $crate::tree::avatar_image(src.as_str())
            });
            let video = <$video_model<'a> as ::slint::Global<'a, C>>::get(component);
            video.on_embed_url(|src: ::slint::SharedString| -> ::slint::SharedString {
                $crate::video::embed_url(src.as_str())
                    .unwrap_or_default()
                    .into()
            });
            video.on_thumbnail_url(|src: ::slint::SharedString| -> ::slint::SharedString {
                $crate::video::thumbnail_url(src.as_str())
                    .unwrap_or_default()
                    .into()
            });
            let date_text = <$date_text_model<'a> as ::slint::Global<'a, C>>::get(component);
            date_text.on_format(
                |date: ::slint::SharedString,
                 _locale: ::slint::SharedString,
                 weekday: ::slint::SharedString,
                 year: ::slint::SharedString,
                 month: ::slint::SharedString,
                 day: ::slint::SharedString,
                 hour: ::slint::SharedString,
                 minute: ::slint::SharedString|
                 -> ::slint::SharedString {
                    let options = $crate::date_format::DateOptions {
                        weekday: weekday.into(),
                        year: year.into(),
                        month: month.into(),
                        day: day.into(),
                        hour: hour.into(),
                        minute: minute.into(),
                    };
                    $crate::date_format::format_text(date.as_str(), &options).into()
                },
            );
            let chart = <$chart_model<'a> as ::slint::Global<'a, C>>::get(component);
            chart.on_value_max(|data: ::slint::ModelRc<$chart_point>| {
                use ::slint::Model;
                let values: Vec<f32> = data.iter().map(|p| p.value).collect();
                $crate::chart::value_max(&values)
            });
            chart.on_donut_start(|data: ::slint::ModelRc<$chart_point>, index: i32| {
                use ::slint::Model;
                let values: Vec<f32> = data.iter().map(|p| p.value).collect();
                $crate::chart::donut_arc(&values, index.max(0) as usize).0
            });
            chart.on_donut_span(|data: ::slint::ModelRc<$chart_point>, index: i32| {
                use ::slint::Model;
                let values: Vec<f32> = data.iter().map(|p| p.value).collect();
                $crate::chart::donut_arc(&values, index.max(0) as usize).1
            });
            chart.on_colour_at(
                |data: ::slint::ModelRc<$chart_point>,
                 fallback: ::slint::ModelRc<::slint::Color>,
                 index: i32| {
                    use ::slint::Model;
                    let i = index.max(0) as usize;
                    let parsed = data
                        .row_data(i)
                        .and_then(|p| $crate::chart::parse_hex(p.color.as_str()));
                    match parsed {
                        Some([r, g, b, a]) => ::slint::Color::from_argb_u8(a, r, g, b),
                        None => {
                            let n = fallback.row_count();
                            if n == 0 {
                                ::slint::Color::from_argb_u8(0, 0, 0, 0)
                            } else {
                                fallback
                                    .row_data(i % n)
                                    .unwrap_or(::slint::Color::from_argb_u8(0, 0, 0, 0))
                            }
                        }
                    }
                },
            );
            let pm = <$pm_model<'a> as ::slint::Global<'a, C>>::get(component);
            pm.on_command(
                |manager: ::slint::SharedString,
                 cmd_type: ::slint::SharedString,
                 pkg: ::slint::SharedString,
                 dev: bool,
                 args: ::slint::SharedString,
                 comment: ::slint::SharedString,
                 prefix: ::slint::SharedString|
                 -> ::slint::SharedString {
                    let options = $crate::package_managers::CommandOptions {
                        pkg: pkg.as_str(),
                        dev,
                        args: args.as_str(),
                        comment: comment.as_str(),
                        prefix: prefix.as_str(),
                    };
                    $crate::package_managers::command(manager.as_str(), cmd_type.as_str(), &options)
                        .into()
                },
            );
            let input_menu = <$input_menu_nav<'a> as ::slint::Global<'a, C>>::get(component);
            input_menu.on_toggle(
                |value: ::slint::SharedString,
                 item: ::slint::SharedString|
                 -> ::slint::SharedString {
                    $crate::input_menu::toggle(value.as_str(), item.as_str()).into()
                },
            );
            input_menu.on_has(
                |value: ::slint::SharedString, item: ::slint::SharedString| -> bool {
                    $crate::input_menu::has(value.as_str(), item.as_str())
                },
            );
            input_menu.on_labels(
                |items: ::slint::ModelRc<$select_item>,
                 value: ::slint::SharedString|
                 -> ::slint::SharedString {
                    use ::slint::Model;
                    let options: Vec<(String, String)> = items
                        .iter()
                        .map(|item| (item.value.to_string(), item.label.to_string()))
                        .collect();
                    $crate::input_menu::labels(&options, value.as_str()).into()
                },
            );
            let sidebar = <$sidebar_model<'a> as ::slint::Global<'a, C>>::get(component);
            sidebar.on_rows(|items: ::slint::ModelRc<$sidebar_item>| {
                use ::slint::Model;
                let nodes: Vec<$crate::sidebar::SidebarNode> = items
                    .iter()
                    .map(|item| $crate::sidebar::SidebarNode {
                        depth: item.depth.max(0) as usize,
                        collapsible: matches!(
                            item.kind,
                            $sidebar_kind::Heading | $sidebar_kind::Pinned | $sidebar_kind::Group
                        ),
                        sub_row: matches!(item.kind, $sidebar_kind::Pinned | $sidebar_kind::Group),
                        open: item.open,
                    })
                    .collect();
                let rows: Vec<$sidebar_row> = $crate::sidebar::visible_rows(&nodes)
                    .into_iter()
                    .map(|r| $sidebar_row {
                        node: r.node as i32,
                        depth: r.depth as i32,
                        has_children: r.has_children,
                        expanded: r.expanded,
                        indented: r.indented,
                    })
                    .collect();
                ::slint::ModelRc::new(::slint::VecModel::from(rows))
            });
            let table = <$table_model<'a> as ::slint::Global<'a, C>>::get(component);
            table.on_matches(
                |rows: ::slint::ModelRc<$table_row>,
                 columns: ::slint::ModelRc<$table_column>,
                 query: ::slint::SharedString,
                 filters: ::slint::ModelRc<$column_filter>| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let ids: Vec<String> = columns.iter().map(|c| c.id.to_string()).collect();
                    let filters: Vec<(usize, String)> = filters
                        .iter()
                        .filter_map(|f| {
                            let index = $crate::table::column_index(&ids, f.column.as_str());
                            usize::try_from(index)
                                .ok()
                                .map(|index| (index, f.value.to_string()))
                        })
                        .collect();
                    let matches = $crate::table::matches(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        query.as_str(),
                        &filters,
                    );
                    ::slint::ModelRc::new(::slint::VecModel::from(matches))
                },
            );
            table.on_items(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 header_in_list: bool,
                 group_column: i32,
                 pin_top: ::slint::ModelRc<::slint::SharedString>,
                 pin_bottom: ::slint::ModelRc<::slint::SharedString>,
                 page_index: i32,
                 page_size: i32,
                 collapsed: ::slint::ModelRc<::slint::SharedString>| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let pin_top: Vec<String> = pin_top.iter().map(|s| s.to_string()).collect();
                    let pin_bottom: Vec<String> =
                        pin_bottom.iter().map(|s| s.to_string()).collect();
                    let collapsed: Vec<String> = collapsed.iter().map(|s| s.to_string()).collect();
                    let items = $crate::table::list_items(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        |row| row.id.to_string(),
                        &matches,
                        header_in_list,
                        group_column,
                        &pin_top,
                        &pin_bottom,
                        (page_index, page_size),
                        &collapsed,
                    );
                    ::slint::ModelRc::new(::slint::VecModel::from(items))
                },
            );
            table.on_pinned_top(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 pin_top: ::slint::ModelRc<::slint::SharedString>,
                 pin_bottom: ::slint::ModelRc<::slint::SharedString>| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let pin_top: Vec<String> = pin_top.iter().map(|s| s.to_string()).collect();
                    let pin_bottom: Vec<String> =
                        pin_bottom.iter().map(|s| s.to_string()).collect();
                    let (top, _) = $crate::table::pinned_split(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        |row| row.id.to_string(),
                        &matches,
                        &pin_top,
                        &pin_bottom,
                    );
                    ::slint::ModelRc::new(::slint::VecModel::from(top))
                },
            );
            table.on_pinned_bottom(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 pin_top: ::slint::ModelRc<::slint::SharedString>,
                 pin_bottom: ::slint::ModelRc<::slint::SharedString>| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let pin_top: Vec<String> = pin_top.iter().map(|s| s.to_string()).collect();
                    let pin_bottom: Vec<String> =
                        pin_bottom.iter().map(|s| s.to_string()).collect();
                    let (_, bottom) = $crate::table::pinned_split(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        |row| row.id.to_string(),
                        &matches,
                        &pin_top,
                        &pin_bottom,
                    );
                    ::slint::ModelRc::new(::slint::VecModel::from(bottom))
                },
            );
            table.on_pinned_rows(
                |header: bool, top: ::slint::ModelRc<i32>, bottom: ::slint::ModelRc<i32>| {
                    use ::slint::Model;
                    let top: Vec<i32> = top.iter().collect();
                    let bottom: Vec<i32> = bottom.iter().collect();
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::table::pinned_rows(
                        header, &top, &bottom,
                    )))
                },
            );
            table.on_concat_items(
                |top: ::slint::ModelRc<i32>,
                 list: ::slint::ModelRc<i32>,
                 bottom: ::slint::ModelRc<i32>| {
                    use ::slint::Model;
                    let top: Vec<i32> = top.iter().collect();
                    let list: Vec<i32> = list.iter().collect();
                    let bottom: Vec<i32> = bottom.iter().collect();
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::table::concat_items(
                        &top, &list, &bottom,
                    )))
                },
            );
            table.on_group_counts(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 group_column: i32,
                 pin_top: ::slint::ModelRc<::slint::SharedString>,
                 pin_bottom: ::slint::ModelRc<::slint::SharedString>,
                 page_index: i32,
                 page_size: i32| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let pin_top: Vec<String> = pin_top.iter().map(|s| s.to_string()).collect();
                    let pin_bottom: Vec<String> =
                        pin_bottom.iter().map(|s| s.to_string()).collect();
                    let counts = $crate::table::group_counts(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        |row| row.id.to_string(),
                        &matches,
                        group_column,
                        &pin_top,
                        &pin_bottom,
                        (page_index, page_size),
                    );
                    ::slint::ModelRc::new(::slint::VecModel::from(counts))
                },
            );
            table.on_column_widths(
                |columns: ::slint::ModelRc<$table_column>,
                 order: ::slint::ModelRc<i32>,
                 available: f32| {
                    use ::slint::Model;
                    let picked: Vec<Option<$table_column>> = order
                        .iter()
                        .map(|index| {
                            usize::try_from(index)
                                .ok()
                                .and_then(|index| columns.row_data(index))
                        })
                        .collect();
                    let declared: Vec<f32> = picked
                        .iter()
                        .map(|c| c.as_ref().map_or(0.0, |c| c.width))
                        .collect();
                    let min: Vec<f32> = picked
                        .iter()
                        .map(|c| c.as_ref().map_or(0.0, |c| c.min_width))
                        .collect();
                    let max: Vec<f32> = picked
                        .iter()
                        .map(|c| c.as_ref().map_or(0.0, |c| c.max_width))
                        .collect();
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::table::column_widths(
                        &declared, &min, &max, available,
                    )))
                },
            );
            table.on_column_pin_counts(
                |columns: ::slint::ModelRc<$table_column>,
                 left: ::slint::ModelRc<::slint::SharedString>,
                 right: ::slint::ModelRc<::slint::SharedString>,
                 hidden: ::slint::ModelRc<::slint::SharedString>| {
                    use ::slint::Model;
                    let ids: Vec<String> = columns.iter().map(|c| c.id.to_string()).collect();
                    let pinnable: Vec<bool> = columns.iter().map(|c| c.pinnable).collect();
                    let hideable: Vec<bool> = columns.iter().map(|c| c.hideable).collect();
                    let left: Vec<String> = left.iter().map(|s| s.to_string()).collect();
                    let right: Vec<String> = right.iter().map(|s| s.to_string()).collect();
                    let hidden: Vec<String> = hidden.iter().map(|s| s.to_string()).collect();
                    let flags = $crate::table::ColumnFlags {
                        pinnable: &pinnable,
                        hideable: &hideable,
                    };
                    ::slint::ModelRc::new(::slint::VecModel::from(
                        $crate::table::column_pin_counts(&ids, &left, &right, &hidden, &flags),
                    ))
                },
            );
            table.on_column_cell_x(
                |widths: ::slint::ModelRc<f32>, left: i32, right: i32, scroll: f32, view: f32| {
                    use ::slint::Model;
                    let widths: Vec<f32> = widths.iter().collect();
                    let xs = $crate::table::column_cell_x(
                        &widths,
                        left.max(0) as usize,
                        right.max(0) as usize,
                        scroll,
                        view,
                    );
                    ::slint::ModelRc::new(::slint::VecModel::from(xs))
                },
            );
            table.on_column_draw_order(|count: i32, left: i32, right: i32| {
                let order = $crate::table::column_draw_order(
                    count.max(0) as usize,
                    left.max(0) as usize,
                    right.max(0) as usize,
                );
                ::slint::ModelRc::new(::slint::VecModel::from(order))
            });
            table.on_column_at(
                |xs: ::slint::ModelRc<f32>, widths: ::slint::ModelRc<f32>, x: f32| {
                    use ::slint::Model;
                    let xs: Vec<f32> = xs.iter().collect();
                    let widths: Vec<f32> = widths.iter().collect();
                    $crate::table::column_at(&xs, &widths, x)
                },
            );
            table.on_sum_width(|widths: ::slint::ModelRc<f32>| {
                use ::slint::Model;
                let widths: Vec<f32> = widths.iter().collect();
                $crate::table::total_width(&widths)
            });
            table.on_span_plan(
                |columns: ::slint::ModelRc<$table_column>,
                 order: ::slint::ModelRc<i32>,
                 spans: ::slint::ModelRc<$cell_span>| {
                    use ::slint::Model;
                    let display_ids: Vec<String> = order
                        .iter()
                        .filter_map(|index| {
                            usize::try_from(index)
                                .ok()
                                .and_then(|index| columns.row_data(index))
                        })
                        .map(|c| c.id.to_string())
                        .collect();
                    let spans: Vec<(String, i32)> = spans
                        .iter()
                        .map(|s| (s.column_id.to_string(), s.colspan))
                        .collect();
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::table::span_plan(
                        &display_ids,
                        &spans,
                    )))
                },
            );
            table.on_span_widths(
                |widths: ::slint::ModelRc<f32>, plan: ::slint::ModelRc<i32>| {
                    use ::slint::Model;
                    let widths: Vec<f32> = widths.iter().collect();
                    let plan: Vec<i32> = plan.iter().collect();
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::table::span_widths(
                        &widths, &plan,
                    )))
                },
            );
            table.on_column_aggregate(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 column: i32,
                 kind: i32| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let values: Vec<String> = matches
                        .iter()
                        .filter_map(|&index| {
                            usize::try_from(index)
                                .ok()
                                .and_then(|index| rows.get(index))
                        })
                        .map(|row| {
                            usize::try_from(column)
                                .ok()
                                .and_then(|column| row.cells.row_data(column))
                                .map_or(String::new(), |cell| cell.to_string())
                        })
                        .collect();
                    ::slint::SharedString::from($crate::table::aggregate(&values, kind))
                },
            );
            table.on_sort_next(
                |sorting: ::slint::ModelRc<$table_sort>, id: ::slint::SharedString, multi: bool| {
                    use ::slint::Model;
                    let current: Vec<(String, bool)> = sorting
                        .iter()
                        .map(|s| (s.column.to_string(), s.descending))
                        .collect();
                    let next: Vec<$table_sort> =
                        $crate::table::sort_next(&current, id.as_str(), multi)
                            .into_iter()
                            .map(|(column, descending)| $table_sort {
                                column: column.into(),
                                descending,
                            })
                            .collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(next))
                },
            );
            table.on_sort_direction(
                |sorting: ::slint::ModelRc<$table_sort>, id: ::slint::SharedString| {
                    use ::slint::Model;
                    let current: Vec<(String, bool)> = sorting
                        .iter()
                        .map(|s| (s.column.to_string(), s.descending))
                        .collect();
                    $crate::table::sort_direction(&current, id.as_str())
                },
            );
            table.on_column_order(
                |columns: ::slint::ModelRc<$table_column>,
                 order: ::slint::ModelRc<::slint::SharedString>,
                 left: ::slint::ModelRc<::slint::SharedString>,
                 right: ::slint::ModelRc<::slint::SharedString>,
                 hidden: ::slint::ModelRc<::slint::SharedString>| {
                    use ::slint::Model;
                    let ids: Vec<String> = columns.iter().map(|c| c.id.to_string()).collect();
                    let pinnable: Vec<bool> = columns.iter().map(|c| c.pinnable).collect();
                    let hideable: Vec<bool> = columns.iter().map(|c| c.hideable).collect();
                    let order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
                    let left: Vec<String> = left.iter().map(|s| s.to_string()).collect();
                    let right: Vec<String> = right.iter().map(|s| s.to_string()).collect();
                    let hidden: Vec<String> = hidden.iter().map(|s| s.to_string()).collect();
                    let flags = $crate::table::ColumnFlags {
                        pinnable: &pinnable,
                        hideable: &hideable,
                    };
                    let items =
                        $crate::table::column_order(&ids, &order, &left, &right, &hidden, &flags);
                    ::slint::ModelRc::new(::slint::VecModel::from(items))
                },
            );
            table.on_is_hidden(
                |hidden: ::slint::ModelRc<::slint::SharedString>, id: ::slint::SharedString| {
                    use ::slint::Model;
                    let hidden: Vec<String> = hidden.iter().map(|s| s.to_string()).collect();
                    $crate::table::is_hidden(&hidden, id.as_str())
                },
            );
            table.on_toggle_hidden(
                |hidden: ::slint::ModelRc<::slint::SharedString>, id: ::slint::SharedString| {
                    use ::slint::Model;
                    let hidden: Vec<String> = hidden.iter().map(|s| s.to_string()).collect();
                    let next = $crate::table::toggle_hidden(&hidden, id.as_str());
                    let next: Vec<::slint::SharedString> =
                        next.into_iter().map(Into::into).collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(next))
                },
            );
            table.on_move_column(
                |columns: ::slint::ModelRc<$table_column>,
                 order: ::slint::ModelRc<::slint::SharedString>,
                 from: ::slint::SharedString,
                 to: ::slint::SharedString| {
                    use ::slint::Model;
                    let ids: Vec<String> = columns.iter().map(|c| c.id.to_string()).collect();
                    let order: Vec<String> = order.iter().map(|s| s.to_string()).collect();
                    let ids = $crate::table::move_column(&ids, &order, from.as_str(), to.as_str());
                    let ids: Vec<::slint::SharedString> = ids.into_iter().map(Into::into).collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(ids))
                },
            );
            table.on_export_csv(
                |columns: ::slint::ModelRc<$table_column>, rows: ::slint::ModelRc<$table_row>| {
                    use ::slint::Model;
                    let headers: Vec<String> =
                        columns.iter().map(|c| c.header.to_string()).collect();
                    let rows: Vec<Vec<String>> = rows
                        .iter()
                        .map(|r| r.cells.iter().map(|c| c.to_string()).collect())
                        .collect();
                    ::slint::SharedString::from($crate::table::export_csv(&headers, &rows))
                },
            );
            table.on_export_json(
                |columns: ::slint::ModelRc<$table_column>, rows: ::slint::ModelRc<$table_row>| {
                    use ::slint::Model;
                    let headers: Vec<String> =
                        columns.iter().map(|c| c.header.to_string()).collect();
                    let rows: Vec<Vec<String>> = rows
                        .iter()
                        .map(|r| r.cells.iter().map(|c| c.to_string()).collect())
                        .collect();
                    ::slint::SharedString::from($crate::table::export_json(&headers, &rows))
                },
            );
            table.on_page_count(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 pin_top: ::slint::ModelRc<::slint::SharedString>,
                 pin_bottom: ::slint::ModelRc<::slint::SharedString>,
                 page_size: i32| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let pin_top: Vec<String> = pin_top.iter().map(|s| s.to_string()).collect();
                    let pin_bottom: Vec<String> =
                        pin_bottom.iter().map(|s| s.to_string()).collect();
                    $crate::table::page_count(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        |row| row.id.to_string(),
                        &matches,
                        &pin_top,
                        &pin_bottom,
                        page_size,
                    )
                },
            );
            table.on_column_index(
                |columns: ::slint::ModelRc<$table_column>, id: ::slint::SharedString| {
                    use ::slint::Model;
                    let ids: Vec<String> = columns.iter().map(|c| c.id.to_string()).collect();
                    $crate::table::column_index(&ids, id.as_str())
                },
            );
            table.on_row_index(
                |rows: ::slint::ModelRc<$table_row>, id: ::slint::SharedString| {
                    use ::slint::Model;
                    let ids: Vec<String> = rows.iter().map(|row| row.id.to_string()).collect();
                    $crate::table::row_index(&ids, id.as_str())
                },
            );
            table.on_group_values(
                |rows: ::slint::ModelRc<$table_row>,
                 matches: ::slint::ModelRc<i32>,
                 group_column: i32,
                 pin_top: ::slint::ModelRc<::slint::SharedString>,
                 pin_bottom: ::slint::ModelRc<::slint::SharedString>,
                 page_index: i32,
                 page_size: i32| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let matches: Vec<i32> = matches.iter().collect();
                    let pin_top: Vec<String> = pin_top.iter().map(|s| s.to_string()).collect();
                    let pin_bottom: Vec<String> =
                        pin_bottom.iter().map(|s| s.to_string()).collect();
                    let values = $crate::table::group_values(
                        &rows,
                        |row| row.cells.iter().map(|c| c.to_string()).collect(),
                        |row| row.id.to_string(),
                        &matches,
                        group_column,
                        &pin_top,
                        &pin_bottom,
                        (page_index, page_size),
                    );
                    let values: Vec<::slint::SharedString> =
                        values.into_iter().map(Into::into).collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(values))
                },
            );
            table.on_selection(
                |rows: ::slint::ModelRc<$table_row>,
                 shown: ::slint::ModelRc<i32>,
                 selected: ::slint::ModelRc<::slint::SharedString>,
                 anchor: i32,
                 target: i32,
                 shift: bool,
                 ctrl: bool| {
                    use ::slint::Model;
                    let rows: Vec<$table_row> = rows.iter().collect();
                    let shown: Vec<i32> = shown.iter().collect();
                    let selected: Vec<String> = selected.iter().map(|s| s.to_string()).collect();
                    let ids = $crate::table::selection_ids(
                        &rows,
                        |row| row.id.to_string(),
                        |row| row.disabled,
                        &shown,
                        &selected,
                        anchor,
                        target,
                        shift,
                        ctrl,
                    );
                    let ids: Vec<::slint::SharedString> = ids.into_iter().map(Into::into).collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(ids))
                },
            );
            table.on_has_footer(|columns: ::slint::ModelRc<$table_column>| {
                use ::slint::Model;
                columns
                    .iter()
                    .any(|c| !c.footer.is_empty() || c.aggregation != $table_aggregation::None)
            });
            table.on_any_icon(|rows: ::slint::ModelRc<$table_row>| {
                use ::slint::Model;
                let rows: Vec<$table_row> = rows.iter().collect();
                $crate::table::any_icon(&rows, |row| row.icon.to_string())
            });

            let cg = <$cg_model<'a> as ::slint::Global<'a, C>>::get(component);
            cg.on_next_value(
                |value: ::slint::ModelRc<::slint::SharedString>,
                 item: ::slint::SharedString,
                 checked: bool,
                 max: i32| {
                    let value = __ui_wire_strings(&value);
                    __ui_wire_model($crate::checkbox_group::next_value(
                        &value,
                        item.as_str(),
                        checked,
                        max,
                    ))
                },
            );
            cg.on_includes(
                |value: ::slint::ModelRc<::slint::SharedString>, item: ::slint::SharedString| {
                    $crate::checkbox_group::includes(&__ui_wire_strings(&value), item.as_str())
                },
            );
            let list = <$list_model<'a> as ::slint::Global<'a, C>>::get(component);
            list.on_select(
                |items: ::slint::ModelRc<$list_item>,
                 value: ::slint::ModelRc<::slint::SharedString>,
                 anchor: i32,
                 index: i32,
                 shift: bool,
                 toggle: bool,
                 multiple: bool| {
                    use ::slint::Model;
                    let rows: Vec<(String, bool)> = items
                        .iter()
                        .map(|item| (item.value.to_string(), item.disabled))
                        .collect();
                    let next = $crate::listbox::select(
                        &rows,
                        &__ui_wire_strings(&value),
                        anchor,
                        index,
                        shift,
                        toggle,
                        multiple,
                    );
                    __ui_wire_model(next)
                },
            );
            list.on_includes(
                |value: ::slint::ModelRc<::slint::SharedString>, item: ::slint::SharedString| {
                    $crate::listbox::includes(&__ui_wire_strings(&value), item.as_str())
                },
            );
            let tags = <$tags_model<'a> as ::slint::Global<'a, C>>::get(component);
            tags.on_append(
                |items: ::slint::ModelRc<$tag_item>, label: ::slint::SharedString| {
                    use ::slint::Model;
                    let items: Vec<$tag_item> = items.iter().collect();
                    let tag = $tag_item {
                        label: label.clone(),
                        value: label,
                    };
                    ::slint::ModelRc::new(::slint::VecModel::from($crate::input_tags::append(
                        &items, tag,
                    )))
                },
            );
            tags.on_remove_at(|items: ::slint::ModelRc<$tag_item>, index: i32| {
                use ::slint::Model;
                let items: Vec<$tag_item> = items.iter().collect();
                ::slint::ModelRc::new(::slint::VecModel::from($crate::input_tags::remove_at(
                    &items, index,
                )))
            });
            tags.on_values(
                |items: ::slint::ModelRc<$tag_item>| -> ::slint::ModelRc<::slint::SharedString> {
                    use ::slint::Model;
                    let values: Vec<::slint::SharedString> =
                        items.iter().map(|item| item.value).collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(values))
                },
            );
            tags.on_trimmed(|text: ::slint::SharedString| -> ::slint::SharedString {
                $crate::input_tags::trimmed(text.as_str()).into()
            });
            tags.on_more_label(
                |template: ::slint::SharedString, count: i32| -> ::slint::SharedString {
                    $crate::input_tags::more_label(template.as_str(), count).into()
                },
            );
            let pin = <$pin_model<'a> as ::slint::Global<'a, C>>::get(component);
            pin.on_char_at(
                |value: ::slint::SharedString, index: i32| -> ::slint::SharedString {
                    $crate::input_pin::char_at(value.as_str(), index).into()
                },
            );
            pin.on_put(
                |value: ::slint::SharedString,
                 length: i32,
                 index: i32,
                 typed: ::slint::SharedString,
                 kind: i32|
                 -> ::slint::SharedString {
                    $crate::input_pin::put(value.as_str(), length, index, typed.as_str(), kind)
                        .into()
                },
            );
            pin.on_accepts(|text: ::slint::SharedString, kind: i32| -> bool {
                $crate::input_pin::accepts(text.as_str(), kind)
            });
            pin.on_is_full(|value: ::slint::SharedString, length: i32| -> bool {
                $crate::input_pin::is_full(value.as_str(), length)
            });
            let file = <$file_model<'a> as ::slint::Global<'a, C>>::get(component);
            file.on_label(
                |files: ::slint::ModelRc<::slint::SharedString>,
                 suffix: ::slint::SharedString|
                 -> ::slint::SharedString {
                    $crate::file_upload::label(&__ui_wire_strings(&files), suffix.as_str()).into()
                },
            );
            file.on_selection(
                |picked: ::slint::ModelRc<::slint::SharedString>, multiple: bool| {
                    __ui_wire_model($crate::file_upload::selection(
                        &__ui_wire_strings(&picked),
                        multiple,
                    ))
                },
            );
            file.on_pick(|accept: ::slint::SharedString, multiple: bool| {
                __ui_wire_model($crate::file_upload::pick(accept.as_str(), multiple))
            });

            let splitter = <$splitter_model<'a> as ::slint::Global<'a, C>>::get(component);
            // The markup's `[SplitterPanel]` and string and float models, as the plain rules take them.
            fn __splitter_list<T: Clone + 'static>(model: &::slint::ModelRc<T>) -> Vec<T> {
                use ::slint::Model;
                model.iter().collect()
            }
            fn __splitter_model<T: Clone + 'static>(items: Vec<T>) -> ::slint::ModelRc<T> {
                ::slint::ModelRc::new(::slint::VecModel::from(items))
            }
            fn __splitter_rules(
                panels: &::slint::ModelRc<$splitter_panel>,
                count: i32,
            ) -> Vec<$crate::splitter::Panel> {
                use ::slint::Model;
                let given: Vec<$crate::splitter::Panel> = panels
                    .iter()
                    .map(|p| $crate::splitter::Panel {
                        min: p.min.to_string(),
                        max: p.max.to_string(),
                        resizable: p.resizable,
                        collapsible: p.collapsible,
                        collapsible_min: p.collapsible_min.to_string(),
                        collapsed: p.collapsed,
                    })
                    .collect();
                $crate::splitter::pad(given, count.max(0) as usize)
            }
            fn __splitter_strings(value: &::slint::ModelRc<::slint::SharedString>) -> Vec<String> {
                __splitter_list(value)
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            }
            splitter.on_sizes(
                |value: ::slint::ModelRc<::slint::SharedString>,
                 panels: ::slint::ModelRc<$splitter_panel>,
                 count: i32,
                 total: f32|
                 -> ::slint::ModelRc<f32> {
                    let rules = __splitter_rules(&panels, count);
                    __splitter_model($crate::splitter::sizes(
                        &__splitter_strings(&value),
                        &rules,
                        total,
                    ))
                },
            );
            splitter.on_offsets(|sizes: ::slint::ModelRc<f32>| -> ::slint::ModelRc<f32> {
                __splitter_model($crate::splitter::offsets(&__splitter_list(&sizes)))
            });
            splitter.on_percentages(
                |sizes: ::slint::ModelRc<f32>, total: f32| -> ::slint::ModelRc<f32> {
                    __splitter_model($crate::splitter::percentages(
                        &__splitter_list(&sizes),
                        total,
                    ))
                },
            );
            splitter.on_percent_values(
                |sizes: ::slint::ModelRc<f32>,
                 total: f32|
                 -> ::slint::ModelRc<::slint::SharedString> {
                    __splitter_model(
                        $crate::splitter::percent_values(&__splitter_list(&sizes), total)
                            .into_iter()
                            .map(::slint::SharedString::from)
                            .collect(),
                    )
                },
            );
            splitter.on_rounded(|sizes: ::slint::ModelRc<f32>| -> ::slint::ModelRc<f32> {
                __splitter_model($crate::splitter::rounded(&__splitter_list(&sizes)))
            });
            splitter.on_boundaries(|count: i32| -> ::slint::ModelRc<i32> {
                __splitter_model($crate::splitter::boundaries(count))
            });
            splitter.on_collapsed(
                |panels: ::slint::ModelRc<$splitter_panel>, count: i32| -> ::slint::ModelRc<bool> {
                    __splitter_model($crate::splitter::collapsed(&__splitter_rules(
                        &panels, count,
                    )))
                },
            );
            splitter.on_enabled(
                |panels: ::slint::ModelRc<$splitter_panel>, count: i32, index: i32| -> bool {
                    $crate::splitter::enabled(&__splitter_rules(&panels, count), index)
                },
            );
            splitter.on_pair_sizes(
                |base: ::slint::ModelRc<f32>,
                 panels: ::slint::ModelRc<$splitter_panel>,
                 count: i32,
                 total: f32,
                 index: i32,
                 delta: f32,
                 symmetric: bool|
                 -> ::slint::ModelRc<f32> {
                    let rules = __splitter_rules(&panels, count);
                    __splitter_model($crate::splitter::pair_sizes(
                        &__splitter_list(&base),
                        &rules,
                        total,
                        index,
                        delta,
                        symmetric,
                    ))
                },
            );
            splitter.on_pair_collapsed(
                |base: ::slint::ModelRc<f32>,
                 panels: ::slint::ModelRc<$splitter_panel>,
                 count: i32,
                 total: f32,
                 index: i32,
                 delta: f32|
                 -> ::slint::ModelRc<bool> {
                    let rules = __splitter_rules(&panels, count);
                    __splitter_model($crate::splitter::pair_collapsed(
                        &__splitter_list(&base),
                        &rules,
                        total,
                        index,
                        delta,
                    ))
                },
            );
            splitter.on_pair_extent(
                |base: ::slint::ModelRc<f32>,
                 panels: ::slint::ModelRc<$splitter_panel>,
                 count: i32,
                 total: f32,
                 index: i32,
                 to_min: bool|
                 -> f32 {
                    let rules = __splitter_rules(&panels, count);
                    $crate::splitter::pair_extent(
                        &__splitter_list(&base),
                        &rules,
                        total,
                        index,
                        to_min,
                    )
                },
            );
            splitter.on_key_step(|delta: ::slint::SharedString, total: f32| -> f32 {
                $crate::splitter::key_step(delta.as_str(), total)
            });
            splitter.on_toggle_target(
                |panels: ::slint::ModelRc<$splitter_panel>, count: i32, index: i32| -> i32 {
                    $crate::splitter::toggle_target(&__splitter_rules(&panels, count), index)
                },
            );
            splitter.on_toggle_ratio(
                |base: ::slint::ModelRc<f32>,
                 panels: ::slint::ModelRc<$splitter_panel>,
                 count: i32,
                 total: f32,
                 target: i32|
                 -> f32 {
                    let rules = __splitter_rules(&panels, count);
                    $crate::splitter::toggle_ratio(&__splitter_list(&base), &rules, total, target)
                },
            );
            splitter.on_toggle_sizes(
                |base: ::slint::ModelRc<f32>,
                 panels: ::slint::ModelRc<$splitter_panel>,
                 count: i32,
                 total: f32,
                 index: i32,
                 saved: f32|
                 -> ::slint::ModelRc<f32> {
                    let rules = __splitter_rules(&panels, count);
                    __splitter_model($crate::splitter::toggle_sizes(
                        &__splitter_list(&base),
                        &rules,
                        total,
                        index,
                        saved,
                    ))
                },
            );
            splitter.on_remember(
                |saved: ::slint::ModelRc<f32>, index: i32, ratio: f32| -> ::slint::ModelRc<f32> {
                    __splitter_model($crate::splitter::remember(
                        &__splitter_list(&saved),
                        index,
                        ratio,
                    ))
                },
            );

            let radio = <$radio_nav<'a> as ::slint::Global<'a, C>>::get(component);
            radio.on_index_of(
                |items: ::slint::ModelRc<$radio_item>, value: ::slint::SharedString| {
                    $crate::radio_nav::index_of(&__radio_options(&items), value.as_str())
                },
            );
            radio.on_first_enabled(
                |items: ::slint::ModelRc<$radio_item>, group_disabled: bool| {
                    $crate::radio_nav::first_enabled(&__radio_options(&items), group_disabled)
                },
            );
            radio.on_next_enabled(
                |items: ::slint::ModelRc<$radio_item>,
                 start: i32,
                 dir: i32,
                 group_disabled: bool| {
                    $crate::radio_nav::next_enabled(
                        &__radio_options(&items),
                        start,
                        dir,
                        group_disabled,
                    )
                },
            );

            // InputDate: the date keys, the calendar cells and the month steps (see `date_input`).
            let date = <$date_model<'a> as ::slint::Global<'a, C>>::get(component);
            date.on_key_of(|text: ::slint::SharedString| {
                $crate::date_input::parse_date_key(text.as_str())
            });
            date.on_text_of(|key: i32| {
                ::slint::SharedString::from($crate::date_input::date_text(key))
            });
            date.on_today_key(|| $crate::date_input::today_key());
            date.on_year_of(|key: i32| $crate::date_input::year_of(key));
            date.on_month_of(|key: i32| $crate::date_input::month_of(key));
            date.on_day_of(|key: i32| $crate::date_input::day_of(key));
            date.on_first_of_month(|key: i32| $crate::date_input::first_of_month(key));
            date.on_step_month(|key: i32, delta: i32| $crate::date_input::step_month(key, delta));
            date.on_weekday(|key: i32| $crate::date_input::weekday(key));
            date.on_cell_key(|view: i32, week_start: i32, index: i32| {
                $crate::date_input::cell_key(view, week_start, index)
            });
            date.on_index_of(|view: i32, week_start: i32, key: i32| {
                $crate::date_input::index_of(view, week_start, key)
            });
            date.on_cells(
                |view: i32, week_start: i32, selected: i32, today: i32, from: i32, to: i32| {
                    let cells: Vec<$calendar_day> =
                        $crate::date_input::cells(view, week_start, selected, today, from, to)
                            .into_iter()
                            .map(|c| $calendar_day {
                                day: c.day,
                                in_month: c.in_month,
                                today: c.today,
                                selected: c.selected,
                                in_range: c.in_range,
                            })
                            .collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(cells))
                },
            );

            // Calendar: the cells, ranges, multiple selection, headings and labels (see `calendar`).
            let calendar = <$calendar_model<'a> as ::slint::Global<'a, C>>::get(component);
            calendar.on_key_of(|text: ::slint::SharedString| {
                $crate::date_input::parse_date_key(text.as_str())
            });
            calendar.on_text_of(|key: i32| {
                ::slint::SharedString::from($crate::date_input::date_text(key))
            });
            calendar.on_today_key(|| $crate::date_input::today_key());
            calendar.on_year_of(|key: i32| $crate::date_input::year_of(key));
            calendar.on_month_of(|key: i32| $crate::date_input::month_of(key));
            calendar.on_first_of_month(|key: i32| $crate::date_input::first_of_month(key));
            calendar
                .on_step_month(|key: i32, delta: i32| $crate::date_input::step_month(key, delta));
            calendar.on_index_of(|shown: i32, week_start: i32, key: i32| {
                $crate::calendar::index_of(shown, week_start, key)
            });
            calendar.on_week_number(|key: i32, week_start: i32| {
                ::slint::SharedString::from(
                    $crate::calendar::week_number(key, week_start).to_string(),
                )
            });
            calendar.on_cell_label(|view: i32, key: i32| {
                ::slint::SharedString::from($crate::calendar::cell_label(view, key))
            });
            calendar.on_date_at(|view: i32, shown: i32, week_start: i32, index: i32| {
                $crate::calendar::key_at(view, shown, week_start, index)
            });
            calendar.on_rows(|shown: i32, week_start: i32| {
                $crate::calendar::rows_in_month(shown, week_start)
            });
            calendar.on_heading(|view: i32, shown: i32| {
                ::slint::SharedString::from($crate::calendar::heading(view, shown))
            });
            calendar.on_weekday_label(|index: i32, format: i32| {
                ::slint::SharedString::from($crate::calendar::weekday_label(index, format))
            });
            calendar.on_indices(|count: i32| {
                ::slint::ModelRc::new(::slint::VecModel::from(
                    (0..count.max(0)).collect::<Vec<i32>>(),
                ))
            });
            calendar.on_keys_of(|dates: ::slint::ModelRc<::slint::SharedString>| {
                ::slint::ModelRc::new(::slint::VecModel::from($crate::calendar::keys(
                    &$crate::calendar::texts(&dates),
                )))
            });
            calendar.on_toggle(
                |dates: ::slint::ModelRc<::slint::SharedString>, date: ::slint::SharedString| {
                    let list =
                        $crate::calendar::toggle(&$crate::calendar::texts(&dates), date.as_str());
                    let rows: Vec<::slint::SharedString> =
                        list.into_iter().map(::slint::SharedString::from).collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(rows))
                },
            );
            calendar.on_range_allowed(
                |start: i32,
                 end: i32,
                 max_days: i32,
                 allow: bool,
                 unavailable: ::slint::ModelRc<i32>| {
                    $crate::calendar::range_allowed(
                        start,
                        end,
                        max_days,
                        allow,
                        &$crate::calendar::ints(&unavailable),
                    )
                },
            );
            calendar.on_cells(
                |view: i32,
                 shown: i32,
                 week_start: i32,
                 selected: ::slint::ModelRc<i32>,
                 from: i32,
                 to: i32,
                 today: i32,
                 min: i32,
                 max: i32,
                 disabled: ::slint::ModelRc<i32>,
                 unavailable: ::slint::ModelRc<i32>| {
                    let selected = $crate::calendar::ints(&selected);
                    let disabled = $crate::calendar::ints(&disabled);
                    let unavailable = $crate::calendar::ints(&unavailable);
                    let limits = $crate::calendar::Limits {
                        today,
                        min,
                        max,
                        disabled: &disabled,
                        unavailable: &unavailable,
                    };
                    let cells: Vec<$calendar_cell> = $crate::calendar::cells(
                        $crate::calendar::View::from_index(view),
                        shown,
                        week_start,
                        &selected,
                        from,
                        to,
                        &limits,
                    )
                    .into_iter()
                    .map(|c| $calendar_cell {
                        date: ::slint::SharedString::from($crate::date_input::date_text(c.key)),
                        selected: c.selected,
                        today: c.today,
                        in_month: c.in_month,
                        disabled: c.disabled,
                        unavailable: c.unavailable,
                    })
                    .collect();
                    ::slint::ModelRc::new(::slint::VecModel::from(cells))
                },
            );

            // InputTime: the time keys (see `date_input`).
            let time = <$time_model<'a> as ::slint::Global<'a, C>>::get(component);
            time.on_key_of(|text: ::slint::SharedString| {
                $crate::date_input::parse_time_key(text.as_str())
            });
            time.on_text_of(|key: i32| {
                ::slint::SharedString::from($crate::date_input::time_text(key))
            });

            // LocaleSelector: the locale rows as select options (see `locale_select`).
            let locale = <$locale_model<'a> as ::slint::Global<'a, C>>::get(component);
            locale.on_items(|locales: ::slint::ModelRc<$locale_item>| {
                use ::slint::Model;
                let rows: Vec<$select_item> = locales
                    .iter()
                    .map(|item| $select_item {
                        label: ::slint::SharedString::from($crate::locale_select::locale_label(
                            item.label.as_str(),
                            item.code.as_str(),
                        )),
                        value: item.code.clone(),
                        ..Default::default()
                    })
                    .collect();
                ::slint::ModelRc::new(::slint::VecModel::from(rows))
            });

            // Accordion, Menu and ContextMenu, Select, ColorHex, Form and ChatPrompt: the rules of their components.
            let accordion = <$accordion_model<'a> as ::slint::Global<'a, C>>::get(component);
            accordion.on_toggled(
                |value: ::slint::ModelRc<::slint::SharedString>, key: ::slint::SharedString| {
                    __ui_wire_model($crate::accordion::toggled(
                        &__ui_wire_strings(&value),
                        key.as_str(),
                    ))
                },
            );
            let menu = <$menu_nav<'a> as ::slint::Global<'a, C>>::get(component);
            menu_rules::wire_nav(&menu);
            let select = <$select_nav<'a> as ::slint::Global<'a, C>>::get(component);
            select_rules::wire_nav(&select);
            let hex = <$color_hex<'a> as ::slint::Global<'a, C>>::get(component);
            color_rules::wire_hex(&hex);
            let form = <$form_values<'a> as ::slint::Global<'a, C>>::get(component);
            form.on_collect(|| {
                let values: Vec<$form_value> = $crate::form::values()
                    .into_iter()
                    .map(|(name, value)| $form_value {
                        name: ::slint::SharedString::from(name),
                        value: ::slint::SharedString::from(value),
                    })
                    .collect();
                ::slint::ModelRc::new(::slint::VecModel::from(values))
            });
            form.on_set_field(
                |name: ::slint::SharedString, value: ::slint::SharedString| {
                    $crate::form::set_field(name.as_str(), value.as_str())
                },
            );
            form.on_set_field_list(
                |name: ::slint::SharedString, values: ::slint::ModelRc<::slint::SharedString>| {
                    let values: Vec<String> = ::slint::Model::iter(&values)
                        .map(|value| value.to_string())
                        .collect();
                    $crate::form::set_field_list(name.as_str(), &values)
                },
            );
            form.on_clear_field(|name: ::slint::SharedString| {
                $crate::form::clear_field(name.as_str())
            });
            let chat = <$chat_prompt_model<'a> as ::slint::Global<'a, C>>::get(component);
            chat.on_submitted_text(|text: ::slint::SharedString| {
                ::slint::SharedString::from(
                    $crate::chat::submitted_text(text.as_str()).unwrap_or_default(),
                )
            });

            // The stack of the window (`LayerStack`, header.slint). One table per window. Its beat advances every 100 ms,
            // only while a layer is registered; a layer re-reports on each beat, and one that stops reporting for two beats
            // is pruned.
            let layers = <$layer_stack<'a> as ::slint::Global<'a, C>>::get(component);
            let table = ::std::rc::Rc::new(::std::cell::RefCell::new(
                $crate::layer_stack::LayerTable::default(),
            ));
            let timer = ::std::rc::Rc::new(::slint::Timer::default());
            let window = ::slint::ComponentHandle::as_weak(component);
            {
                let table = ::std::rc::Rc::clone(&table);
                layers.on_next_key(move || {
                    ::slint::SharedString::from(table.borrow_mut().fresh_key())
                });
            }
            {
                let table = ::std::rc::Rc::clone(&table);
                let timer = ::std::rc::Rc::clone(&timer);
                layers.on_report(
                    move |key: ::slint::SharedString,
                          banner: bool,
                          stack: i32,
                          height: f32,
                          beat: i32| {
                        table
                            .borrow_mut()
                            .report(key.as_str(), banner, stack, height, beat);
                        if !timer.running() {
                            timer.restart();
                        }
                    },
                );
            }
            {
                let table = ::std::rc::Rc::clone(&table);
                layers.on_top_of(move |key: ::slint::SharedString, _revision: i32| -> f32 {
                    table.borrow().top_of(key.as_str())
                });
            }
            layers.on_hidden(|scroll_y: f32, scroll_down: bool| -> bool {
                $crate::layer_stack::hidden(scroll_y, scroll_down)
            });
            {
                let table = ::std::rc::Rc::clone(&table);
                let timer_weak = ::std::rc::Rc::downgrade(&timer);
                timer.start(
                    ::slint::TimerMode::Repeated,
                    ::std::time::Duration::from_millis(100),
                    move || {
                        let Some(window) = window.upgrade() else {
                            return;
                        };
                        let (beat, empty) = {
                            let mut table = table.borrow_mut();
                            (table.tick(), table.is_empty())
                        };
                        <$layer_stack as ::slint::Global<'_, C>>::get(&window).set_beat(beat);
                        if empty {
                            if let Some(timer) = timer_weak.upgrade() {
                                timer.stop();
                            }
                        }
                    },
                );
            }
            timer.stop();
        }

        // The rules of the Menu and ContextMenu, Select and ColorHex components. Each is its own module, so the helpers the
        // macros emit (`entries`, `wire_nav`, ...) do not clash.
        pub mod menu_rules {
            #[allow(unused_imports)]
            use super::*;
            $crate::wire_menu!(
                $menu_item,
                $menu_row,
                $menu_nav,
                $menu_kind,
                $check_state,
                $ui_palette
            );
        }
        pub mod select_rules {
            #[allow(unused_imports)]
            use super::*;
            $crate::wire_select!($select_item, $select_nav);
        }
        pub mod color_rules {
            #[allow(unused_imports)]
            use super::*;
            $crate::wire_color_hex!($color_hex);
        }

        /// The RadioGroup options as `(value, disabled)` pairs, the shape the `radio_nav` rules read.
        fn __radio_options(items: &::slint::ModelRc<$radio_item>) -> Vec<(String, bool)> {
            use ::slint::Model;
            items
                .iter()
                .map(|item| (item.value.to_string(), item.disabled))
                .collect()
        }

        /// The generated `UiState` fields in `STATES` order (`rimelight_design::ui_data::STATES`). Slint has no reflection
        /// over struct fields, so this list follows the generator's order and changes with it.
        fn __ui_wire_state(state: &$state) -> $crate::ui::State {
            $crate::ui::State::from_flags(&[
                state.hovered,
                state.pressed,
                state.focused,
                state.focus_visible,
                state.focus_within,
                state.disabled,
                state.invalid,
                state.selected,
                state.unselected,
                state.highlighted,
                state.dragging,
                state.danger,
                state.icon_only,
                state.loading,
                state.checked,
                state.unchecked,
                state.indeterminate,
                state.open,
                state.closed,
                state.expanded,
                state.collapsed,
                state.visible,
                state.active_item,
                state.inactive,
                state.current,
                state.completed,
                state.today,
                state.outside_month,
                state.unavailable,
                state.selectable,
                state.drop_top,
                state.drop_bottom,
                state.drop_left,
                state.drop_right,
                state.intersecting,
                state.transitioning,
                state.cross,
                state.edge_start,
                state.edge_end,
                state.vertical,
                state.horizontal,
                state.first,
                state.middle,
                state.last,
                state.grouped,
                state.even,
                state.rtl,
                state.empty,
            ])
        }

        /// The strings of a Slint `[string]` model.
        fn __ui_wire_strings(model: &::slint::ModelRc<::slint::SharedString>) -> Vec<String> {
            use ::slint::Model;
            model.iter().map(|s| s.to_string()).collect()
        }

        /// A Slint `[string]` model from Rust strings.
        fn __ui_wire_model(values: Vec<String>) -> ::slint::ModelRc<::slint::SharedString> {
            let values: Vec<::slint::SharedString> = values.into_iter().map(Into::into).collect();
            ::slint::ModelRc::new(::slint::VecModel::from(values))
        }

        fn __ui_wire_env(env: &$env) -> $crate::ui::Env {
            $crate::ui::Env {
                dark: env.dark,
                zoom: env.zoom,
                text_scale: env.text_scale,
                viewport_width: env.viewport_width,
                reduced_motion: env.reduced_motion,
            }
        }

        fn __ui_wire_align(
            align: $crate::ui::Align,
        ) -> ::slint::private_unstable_api::re_exports::LayoutAlignment {
            use ::slint::private_unstable_api::re_exports::LayoutAlignment as L;
            match align {
                $crate::ui::Align::Start => L::Start,
                $crate::ui::Align::Center => L::Center,
                $crate::ui::Align::End => L::End,
                $crate::ui::Align::Stretch => L::Stretch,
                $crate::ui::Align::SpaceBetween => L::SpaceBetween,
                $crate::ui::Align::SpaceAround => L::SpaceAround,
                $crate::ui::Align::SpaceEvenly => L::SpaceEvenly,
            }
        }

        fn __ui_wire_box(s: $crate::ui::BoxStyle) -> $box_style {
            $box_style {
                background: s.background,
                border_color: s.border_color,
                border_width: s.border_width,
                border_width_top: s.border_sides[0],
                border_width_right: s.border_sides[1],
                border_width_bottom: s.border_sides[2],
                border_width_left: s.border_sides[3],
                radius_top_left: s.radius_top_left,
                radius_top_right: s.radius_top_right,
                radius_bottom_left: s.radius_bottom_left,
                radius_bottom_right: s.radius_bottom_right,
                padding_left: s.padding_left,
                padding_top: s.padding_top,
                padding_right: s.padding_right,
                padding_bottom: s.padding_bottom,
                margin_top: s.margin[0],
                margin_right: s.margin[1],
                margin_bottom: s.margin[2],
                margin_left: s.margin[3],
                spacing: s.spacing,
                fill_width: s.fill_width,
                fill_height: s.fill_height,
                width: s.width,
                height: s.height,
                width_fraction: s.width_fraction,
                height_fraction: s.height_fraction,
                min_width: s.min_width,
                min_height: s.min_height,
                max_width: s.max_width,
                max_height: s.max_height,
                aspect_ratio: s.aspect_ratio,
                outline_color: s.outline_color,
                outline_width: s.outline_width,
                outline_offset: s.outline_offset,
                ring_offset_color: s.ring_offset_color,
                shadow_color: s.shadow_color,
                shadow_blur: s.shadow_blur,
                shadow_offset_y: s.shadow_offset_y,
                shadow_spread: s.shadow_spread,
                opacity: s.opacity,
                visible: s.visible,
                alignment: __ui_wire_align(s.alignment),
                cross_alignment: __ui_wire_align(s.cross_alignment),
                column: s.column,
                flex_grow: s.flex_grow,
                flex_shrink: s.flex_shrink,
                flex_basis: s.flex_basis,
                flex_basis_fraction: s.flex_basis_fraction,
                clip_x: s.clip_x,
                clip_y: s.clip_y,
                z_index: s.z_index,
                pointer_events: s.pointer_events,
                cursor: __ui_wire_cursor(s.cursor),
                translate_x: s.translate[0],
                translate_y: s.translate[1],
                translate_fraction_x: s.translate_fraction[0],
                translate_fraction_y: s.translate_fraction[1],
                scale: s.scale,
                rotate: s.rotate,
                transform_origin_x: s.transform_origin[0],
                transform_origin_y: s.transform_origin[1],
                backdrop_blur: s.backdrop_blur,
                fill: s.fill,
                stroke: s.stroke,
                stroke_width: s.stroke_width,
            }
        }

        fn __ui_wire_cursor(cursor: &str) -> $cursor {
            match cursor {
                "arrow" | "default" => $cursor::Arrow,
                "pointer" => $cursor::Pointer,
                "wait" => $cursor::Wait,
                "text" => $cursor::Text,
                "move" => $cursor::Move,
                "help" => $cursor::Help,
                "not-allowed" => $cursor::NotAllowed,
                "none" => $cursor::Hidden,
                "grab" => $cursor::Grab,
                "grabbing" => $cursor::Grabbing,
                "crosshair" => $cursor::Crosshair,
                "col-resize" => $cursor::ColResize,
                "row-resize" => $cursor::RowResize,
                "ew-resize" => $cursor::EwResize,
                "ns-resize" => $cursor::NsResize,
                _ => $cursor::Auto,
            }
        }

        fn __ui_wire_text(s: $crate::ui::TextStyle) -> $text_style {
            use ::slint::private_unstable_api::re_exports::{
                TextHorizontalAlignment as H, TextOverflow as O, TextWrap as W,
            };
            $text_style {
                color: s.color,
                font_size: s.font_size,
                font_weight: s.font_weight,
                font_family: s.font_family.into(),
                font_italic: s.italic,
                letter_spacing: s.letter_spacing,
                line_height: s.line_height,
                wrap: match s.wrap {
                    $crate::ui::Wrap::NoWrap => W::NoWrap,
                    $crate::ui::Wrap::WordWrap => W::WordWrap,
                },
                overflow: match s.overflow {
                    $crate::ui::Overflow::Clip => O::Clip,
                    $crate::ui::Overflow::Elide => O::Elide,
                },
                line_clamp: s.line_clamp as i32,
                uppercase: s.uppercase,
                lowercase: s.lowercase,
                capitalize: s.capitalize,
                underline: s.underline,
                line_through: s.line_through,
                horizontal_alignment: match s.horizontal_alignment {
                    $crate::ui::TextAlign::Left => H::Left,
                    $crate::ui::TextAlign::Center => H::Center,
                    $crate::ui::TextAlign::Right => H::Right,
                },
                visible: s.visible,
            }
        }
    };
}

/// Emits `install_ui_strings`, which sets every property of the generated `UiStrings` global of one window to its built-in
/// text: English, or Portuguese when `portuguese` is set (`rimelight_design::ui_data::UI_STRINGS`). The argument is the
/// generated `UiStrings` global. Expand it in the app crate next to `wire_ui!`; call it once per window, and again when the
/// language changes.
#[macro_export]
macro_rules! wire_ui_strings {
    ($strings:ident $(,)?) => {
        /// Sets every `UiStrings` property of the window `component` to its built-in text for the language.
        pub fn install_ui_strings<'a, C>(component: &'a C, portuguese: bool)
        where
            C: ::slint::ComponentHandle,
            $strings<'a>: ::slint::Global<'a, C>,
        {
            use $crate::ui::ui_string;
            let g = <$strings<'a> as ::slint::Global<'a, C>>::get(component);
            g.set_chat_label(ui_string("chat.label", portuguese).into());
            g.set_chat_messages_label(ui_string("chat-messages.label", portuguese).into());
            g.set_chat_prompt_label(ui_string("chat-prompt.label", portuguese).into());
            g.set_chat_prompt_placeholder(ui_string("chat-prompt.placeholder", portuguese).into());
            g.set_chat_prompt_submit_send(ui_string("chat-prompt-submit.send", portuguese).into());
            g.set_chat_prompt_submit_stop(ui_string("chat-prompt-submit.stop", portuguese).into());
            g.set_chat_reasoning_label(ui_string("chat-reasoning.label", portuguese).into());
            g.set_chat_palette_label(ui_string("chat-palette.label", portuguese).into());
            g.set_chat_tool_status_pending(
                ui_string("chat-tool.status.pending", portuguese).into(),
            );
            g.set_chat_tool_status_running(
                ui_string("chat-tool.status.running", portuguese).into(),
            );
            g.set_chat_tool_status_completed(
                ui_string("chat-tool.status.completed", portuguese).into(),
            );
            g.set_chat_tool_status_error(ui_string("chat-tool.status.error", portuguese).into());
            g.set_command_palette_label(ui_string("command-palette.label", portuguese).into());
            g.set_command_palette_input(ui_string("command-palette.input", portuguese).into());
            g.set_color_picker_label(ui_string("color-picker.label", portuguese).into());
            g.set_dock_label(ui_string("dock.label", portuguese).into());
            g.set_link_opens_in_new_tab(ui_string("link.opens-in-new-tab", portuguese).into());
            g.set_error_status(ui_string("error.status", portuguese).into());
            g.set_error_home(ui_string("error.home", portuguese).into());
            g.set_error_retry(ui_string("error.retry", portuguese).into());
            g.set_error_details(ui_string("error.details", portuguese).into());
            g.set_error_titles_400(ui_string("error.titles.400", portuguese).into());
            g.set_error_titles_401(ui_string("error.titles.401", portuguese).into());
            g.set_error_titles_403(ui_string("error.titles.403", portuguese).into());
            g.set_error_titles_404(ui_string("error.titles.404", portuguese).into());
            g.set_error_titles_408(ui_string("error.titles.408", portuguese).into());
            g.set_error_titles_429(ui_string("error.titles.429", portuguese).into());
            g.set_error_titles_500(ui_string("error.titles.500", portuguese).into());
            g.set_error_titles_503(ui_string("error.titles.503", portuguese).into());
            g.set_error_titles_client(ui_string("error.titles.client", portuguese).into());
            g.set_error_titles_server(ui_string("error.titles.server", portuguese).into());
            g.set_error_descriptions_400(ui_string("error.descriptions.400", portuguese).into());
            g.set_error_descriptions_401(ui_string("error.descriptions.401", portuguese).into());
            g.set_error_descriptions_403(ui_string("error.descriptions.403", portuguese).into());
            g.set_error_descriptions_404(ui_string("error.descriptions.404", portuguese).into());
            g.set_error_descriptions_408(ui_string("error.descriptions.408", portuguese).into());
            g.set_error_descriptions_429(ui_string("error.descriptions.429", portuguese).into());
            g.set_error_descriptions_500(ui_string("error.descriptions.500", portuguese).into());
            g.set_error_descriptions_503(ui_string("error.descriptions.503", portuguese).into());
            g.set_error_descriptions_client(
                ui_string("error.descriptions.client", portuguese).into(),
            );
            g.set_error_descriptions_server(
                ui_string("error.descriptions.server", portuguese).into(),
            );
            g.set_locale_selector_label(ui_string("locale-selector.label", portuguese).into());
            g.set_audio_download_track(ui_string("audio.download-track", portuguese).into());
            g.set_audio_open_source(ui_string("audio.open-source", portuguese).into());
            g.set_audio_seek(ui_string("audio.seek", portuguese).into());
            g.set_audio_volume_hint(ui_string("audio.volume-hint", portuguese).into());
            g.set_audio_volume_level(ui_string("audio.volume-level", portuguese).into());
            g.set_audio_previous(ui_string("audio.previous", portuguese).into());
            g.set_audio_next(ui_string("audio.next", portuguese).into());
            g.set_audio_speed_hint(ui_string("audio.speed-hint", portuguese).into());
            g.set_audio_playback_speed(ui_string("audio.playback-speed", portuguese).into());
            g.set_audio_artwork(ui_string("audio.artwork", portuguese).into());
            g.set_audio_player(ui_string("audio.player", portuguese).into());
            g.set_audio_mute(ui_string("audio.mute", portuguese).into());
            g.set_audio_unmute(ui_string("audio.unmute", portuguese).into());
            g.set_audio_play(ui_string("audio.play", portuguese).into());
            g.set_audio_pause(ui_string("audio.pause", portuguese).into());
            g.set_audio_skip_back(ui_string("audio.skip-back", portuguese).into());
            g.set_audio_skip_forward(ui_string("audio.skip-forward", portuguese).into());
            g.set_audio_repeat_off(ui_string("audio.repeat-off", portuguese).into());
            g.set_audio_repeat_all(ui_string("audio.repeat-all", portuguese).into());
            g.set_audio_repeat_one(ui_string("audio.repeat-one", portuguese).into());
            g.set_audio_speed_button(ui_string("audio.speed-button", portuguese).into());
            g.set_audio_playlist(ui_string("audio.playlist", portuguese).into());
            g.set_audio_track(ui_string("audio.track", portuguese).into());
            g.set_audio_hide_transcript(ui_string("audio.hide-transcript", portuguese).into());
            g.set_audio_show_transcript(ui_string("audio.show-transcript", portuguese).into());
            g.set_breadcrumb_label(ui_string("breadcrumb.label", portuguese).into());
            g.set_browser_navigation(ui_string("browser.navigation", portuguese).into());
            g.set_browser_back(ui_string("browser.back", portuguese).into());
            g.set_browser_forward(ui_string("browser.forward", portuguese).into());
            g.set_browser_reload(ui_string("browser.reload", portuguese).into());
            g.set_carousel_previous(ui_string("carousel.previous", portuguese).into());
            g.set_carousel_next(ui_string("carousel.next", portuguese).into());
            g.set_carousel_slides(ui_string("carousel.slides", portuguese).into());
            g.set_carousel_label(ui_string("carousel.label", portuguese).into());
            g.set_carousel_go_to_slide(ui_string("carousel.goToSlide", portuguese).into());
            g.set_color_area_thumb(ui_string("color-area.thumb", portuguese).into());
            g.set_color_slider_thumb(ui_string("color-slider.thumb", portuguese).into());
            g.set_sidebar_toggle(ui_string("sidebar.toggle", portuguese).into());
            g.set_sidebar_collapse(ui_string("sidebar.collapse", portuguese).into());
            g.set_search_placeholder(ui_string("search.placeholder", portuguese).into());
            g.set_search_type_to_search(ui_string("search.type-to-search", portuguese).into());
            g.set_search_label(ui_string("search.label", portuguese).into());
            g.set_search_close(ui_string("search.close", portuguese).into());
            g.set_search_press_to_close(ui_string("search.press-to-close", portuguese).into());
            g.set_search_no_results(ui_string("search.no-results", portuguese).into());
            g.set_search_site_search(ui_string("search.site-search", portuguese).into());
            g.set_search_untitled(ui_string("search.untitled", portuguese).into());
            g.set_search_shortcut_open(ui_string("search.shortcut-open", portuguese).into());
            g.set_search_shortcut_quick(ui_string("search.shortcut-quick", portuguese).into());
            g.set_search_shortcut_quick_description(
                ui_string("search.shortcut-quick-description", portuguese).into(),
            );
            g.set_search_esc(ui_string("search.esc", portuguese).into());
            g.set_drawer_close(ui_string("drawer.close", portuguese).into());
            g.set_image_unavailable(ui_string("image.unavailable", portuguese).into());
            g.set_image_source(ui_string("image.source", portuguese).into());
            g.set_image_format(ui_string("image.format", portuguese).into());
            g.set_image_dimensions(ui_string("image.dimensions", portuguese).into());
            g.set_image_size(ui_string("image.size", portuguese).into());
            g.set_image_alt(ui_string("image.alt", portuguese).into());
            g.set_image_download(ui_string("image.download", portuguese).into());
            g.set_image_fetching(ui_string("image.fetching", portuguese).into());
            g.set_image_size_unavailable(ui_string("image.sizeUnavailable", portuguese).into());
            g.set_image_none(ui_string("image.none", portuguese).into());
            g.set_actions_close(ui_string("actions.close", portuguese).into());
            g.set_input_number_increment(ui_string("input-number.increment", portuguese).into());
            g.set_input_number_decrement(ui_string("input-number.decrement", portuguese).into());
            g.set_input_pin_label(ui_string("input-pin.label", portuguese).into());
            g.set_input_pin_digit_label(ui_string("input-pin.digitLabel", portuguese).into());
            g.set_modal_close(ui_string("modal.close", portuguese).into());
            g.set_package_managers_copy(ui_string("package-managers.copy", portuguese).into());
            g.set_package_managers_copied(ui_string("package-managers.copied", portuguese).into());
            g.set_package_managers_copy_button(
                ui_string("package-managers.copyButton", portuguese).into(),
            );
            g.set_pagination_label(ui_string("pagination.label", portuguese).into());
            g.set_pagination_previous(ui_string("pagination.previous", portuguese).into());
            g.set_pagination_next(ui_string("pagination.next", portuguese).into());
            g.set_route_announcer_loading(ui_string("route-announcer.loading", portuguese).into());
            g.set_route_announcer_prefix(ui_string("route-announcer.prefix", portuguese).into());
            g.set_scroll_to_top_label(ui_string("scroll-to-top.label", portuguese).into());
            g.set_shortcuts_close(ui_string("shortcuts.close", portuguese).into());
            g.set_shortcuts_press_to_close(
                ui_string("shortcuts.press-to-close", portuguese).into(),
            );
            g.set_shortcuts_title(ui_string("shortcuts.title", portuguese).into());
            g.set_shortcuts_empty(ui_string("shortcuts.empty", portuguese).into());
            g.set_shortcuts_show_shortcuts(
                ui_string("shortcuts.show-shortcuts", portuguese).into(),
            );
            g.set_shortcuts_show_shortcuts_description(
                ui_string("shortcuts.show-shortcuts-description", portuguese).into(),
            );
            g.set_slideover_close(ui_string("slideover.close", portuguese).into());
            g.set_splitter_resize(ui_string("splitter.resize", portuguese).into());
            g.set_table_loading(ui_string("table.loading", portuguese).into());
            g.set_table_search_placeholder(ui_string("table.searchPlaceholder", portuguese).into());
            g.set_table_export(ui_string("table.export", portuguese).into());
            g.set_table_export_csv(ui_string("table.exportCsv", portuguese).into());
            g.set_table_export_json(ui_string("table.exportJson", portuguese).into());
            g.set_table_columns(ui_string("table.columns", portuguese).into());
            g.set_table_empty(ui_string("table.empty", portuguese).into());
            g.set_toc_heading(ui_string("toc.heading", portuguese).into());
            g.set_tabs_more(ui_string("tabs.more", portuguese).into());
            g.set_tabs_more_tabs(ui_string("tabs.moreTabs", portuguese).into());
            g.set_theme_toggle(ui_string("theme.toggle", portuguese).into());
            g.set_theme_system(ui_string("theme.system", portuguese).into());
            g.set_theme_light(ui_string("theme.light", portuguese).into());
            g.set_theme_dark(ui_string("theme.dark", portuguese).into());
            g.set_theme_cycle(ui_string("theme.cycle", portuguese).into());
            g.set_theme_cycle_description(ui_string("theme.cycle-description", portuguese).into());
            g.set_toast_close(ui_string("toast.close", portuguese).into());
            g.set_image_viewer_close(ui_string("image-viewer.close", portuguese).into());
            g.set_tree_expand(ui_string("tree.expand", portuguese).into());
            g.set_tree_collapse(ui_string("tree.collapse", portuguese).into());
            g.set_video_default_title(ui_string("video.defaultTitle", portuguese).into());
            g.set_video_play_label(ui_string("video.playLabel", portuguese).into());
            g.set_video_unavailable_label(ui_string("video.unavailableLabel", portuguese).into());
            g.set_browser_mockup_label(ui_string("browser-mockup.label", portuguese).into());
            g.set_browser_mockup_label_with_url(
                ui_string("browser-mockup.labelWithUrl", portuguese).into(),
            );
            g.set_chart_line_label(ui_string("chart.lineLabel", portuguese).into());
            g.set_chart_pie_label(ui_string("chart.pieLabel", portuguese).into());
            g.set_compare_label(ui_string("compare.label", portuguese).into());
            g.set_compare_before_alt(ui_string("compare.beforeAlt", portuguese).into());
            g.set_compare_after_alt(ui_string("compare.afterAlt", portuguese).into());
            g.set_banner_close(ui_string("banner.close", portuguese).into());
            g.set_callout_close(ui_string("callout.close", portuguese).into());
            g.set_confirm_cancel(ui_string("confirm.cancel", portuguese).into());
            g.set_confirm_confirm(ui_string("confirm.confirm", portuguese).into());
            g.set_toaster_signed_in(ui_string("toaster.signed-in", portuguese).into());
            g.set_toaster_account_created(ui_string("toaster.account-created", portuguese).into());
            g.set_share_label(ui_string("share.label", portuguese).into());
            g.set_share_copied(ui_string("share.copied", portuguese).into());
            g.set_calendar_default_label(ui_string("calendar.defaultLabel", portuguese).into());
            g.set_calendar_previous_month(ui_string("calendar.previousMonth", portuguese).into());
            g.set_calendar_next_month(ui_string("calendar.nextMonth", portuguese).into());
            g.set_calendar_previous_year(ui_string("calendar.previousYear", portuguese).into());
            g.set_calendar_next_year(ui_string("calendar.nextYear", portuguese).into());
            g.set_surround_previous(ui_string("surround.previous", portuguese).into());
            g.set_surround_next(ui_string("surround.next", portuguese).into());
            g.set_layout_grid_shortcut_label(
                ui_string("layout-grid.shortcut.label", portuguese).into(),
            );
            g.set_layout_grid_shortcut_description(
                ui_string("layout-grid.shortcut.description", portuguese).into(),
            );
            g.set_layout_grid_shortcut_category(
                ui_string("layout-grid.shortcut.category", portuguese).into(),
            );
            g.set_file_upload_title(ui_string("file-upload.title", portuguese).into());
            g.set_file_upload_accepted(ui_string("file-upload.accepted", portuguese).into());
            g.set_file_upload_files_selected(
                ui_string("file-upload.files-selected", portuguese).into(),
            );
            g.set_input_menu_placeholder(ui_string("input-menu.placeholder", portuguese).into());
            g.set_input_menu_no_results(ui_string("input-menu.no-results", portuguese).into());
            g.set_input_tags_placeholder(ui_string("input-tags.placeholder", portuguese).into());
            g.set_input_tags_more(ui_string("input-tags.more", portuguese).into());
            g.set_input_clear(ui_string("input.clear", portuguese).into());
            g.set_input_show_password(ui_string("input.show-password", portuguese).into());
            g.set_input_hide_password(ui_string("input.hide-password", portuguese).into());
            g.set_select_placeholder(ui_string("select.placeholder", portuguese).into());
            g.set_close(ui_string("close", portuguese).into());
            g.set_copy_markdown_copy(ui_string("copy-markdown.copy", portuguese).into());
            g.set_copy_markdown_copied(ui_string("copy-markdown.copied", portuguese).into());
        }
    };
}
