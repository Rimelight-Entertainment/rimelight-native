//! The gallery's Rust side on the interpreter: the `SelectNav`, `MenuNav` and `ColorHex` callbacks, the command palette and
//! the shell story. The rules come from `rimelight_ui_kit` (`select`, `menu`, `color`) and `rimelight_shell` (`palette`,
//! `badge`). This file converts the interpreter's values to the rules' plain types and the results back to values. The
//! sample data the palette and the shell show is in [`crate::sample`].

use rimelight_design::ui_data::STATES;
use rimelight_shell::{badge, palette};
use rimelight_ui_kit::{color, menu, select, splitter, ui as kit};
use slint::{ComponentHandle as _, Image};
use slint_interpreter::{ComponentInstance, Value};

use crate::sample;
use crate::values::{
    enumeration, field, flag, image, int, length, list, number, record, rows, text, variant_name,
};

fn on_global(
    ui: &ComponentInstance,
    global: &str,
    name: &str,
    callback: impl Fn(&[Value]) -> Value + 'static,
) {
    if let Err(e) = ui.set_global_callback(global, name, callback) {
        panic!("{global}.{name}: {e}");
    }
}

fn on(ui: &ComponentInstance, name: &str, callback: impl Fn(&[Value]) -> Value + 'static) {
    if let Err(e) = ui.set_callback(name, callback) {
        panic!("gallery callback {name}: {e}");
    }
}

fn set(ui: &ComponentInstance, name: &str, value: Value) {
    if let Err(e) = ui.set_property(name, value) {
        panic!("gallery property {name}: {e}");
    }
}

fn arg(args: &[Value], index: usize) -> Value {
    args.get(index).cloned().unwrap_or_default()
}

// Select (S6).

/// The Slint options (the markup's `SelectItem` values) as the rules see them.
fn select_entries(value: &Value) -> Vec<select::Entry> {
    rows(value)
        .iter()
        .map(|option| select::Entry {
            value: text(field(option, "value")).to_string(),
            label: text(field(option, "label")).to_string(),
            disabled: flag(field(option, "disabled")),
            group: text(field(option, "group")).to_string(),
        })
        .collect()
}

/// One option value rebuilt from its fields, as the markup reads it (the six fields of `SelectItem`).
fn select_option_copy(option: &Value) -> Value {
    record([
        ("value", Value::String(text(field(option, "value")))),
        ("label", Value::String(text(field(option, "label")))),
        ("icon", Value::String(text(field(option, "icon")))),
        ("badge", Value::String(text(field(option, "badge")))),
        ("disabled", Value::Bool(flag(field(option, "disabled")))),
        ("group", Value::String(text(field(option, "group")))),
    ])
}

/// One option as a value (the gallery test builds a list with it).
#[cfg(test)]
pub fn select_option_value(value: &str, label: &str, disabled: bool) -> Value {
    record([
        ("value", Value::String(value.into())),
        ("label", Value::String(label.into())),
        ("icon", Value::String("".into())),
        ("badge", Value::String("".into())),
        ("disabled", Value::Bool(disabled)),
        ("group", Value::String("".into())),
    ])
}

/// The `SelectNav` callbacks, answered by `rimelight_ui_kit::select`.
pub fn wire_select(ui: &ComponentInstance) {
    const NAV: &str = "SelectNav";
    on_global(ui, NAV, "next-enabled", |args| {
        let options = select_entries(&arg(args, 0));
        Value::Number(select::next_enabled(&options, int(arg(args, 1)), int(arg(args, 2))).into())
    });
    on_global(ui, NAV, "typeahead", |args| {
        let options = select_entries(&arg(args, 0));
        let typed = text(arg(args, 2));
        Value::Number(select::typeahead(&options, int(arg(args, 1)), typed.as_str()).into())
    });
    on_global(ui, NAV, "heading-count", |args| {
        let options = select_entries(&arg(args, 0));
        Value::Number(select::heading_count(&options).into())
    });
    on_global(ui, NAV, "index-of", |args| {
        let options = select_entries(&arg(args, 0));
        let value = text(arg(args, 1));
        Value::Number(select::index_of(&options, value.as_str()).into())
    });
    on_global(ui, NAV, "filter-options", |args| {
        let query = text(arg(args, 1));
        let kept: Vec<Value> = rows(&arg(args, 0))
            .iter()
            .filter(|option| {
                select::matches_query(text(field(option, "label")).as_str(), query.as_str())
            })
            .map(select_option_copy)
            .collect();
        list(kept)
    });
}

// ColorPicker's Hex field (`ColorHex.parse-hex`).

/// The `ColorHex` callback, answered by `rimelight_ui_kit::color`.
pub fn wire_colour(ui: &ComponentInstance) {
    on_global(ui, "ColorHex", "parse-hex", |args| {
        let colour = color::parse_colour(text(arg(args, 0)).as_str());
        Value::Brush(slint::Brush::SolidColor(colour))
    });
}

// The `*Model` globals of rimelight_ui: the pure callbacks the components call (rows, searches, date and cell keys, the
// table's items and exports). `wire_ui!` installs them in the apps; the gallery installs the same rules from
// `rimelight_ui_kit`, converting the interpreter's values to the rules' plain types and back. `FileUploadModel.pick` is
// left out: with no handler it returns no files, so the gallery never opens a native dialog.

fn strings(value: &Value) -> Vec<String> {
    rows(value)
        .into_iter()
        .map(|v| text(v).to_string())
        .collect()
}

fn string_list(values: Vec<String>) -> Value {
    list(
        values
            .into_iter()
            .map(|s| Value::String(s.into()))
            .collect(),
    )
}

fn ints(value: &Value) -> Vec<i32> {
    rows(value).into_iter().map(int).collect()
}

fn int_list(values: Vec<i32>) -> Value {
    list(
        values
            .into_iter()
            .map(|n| Value::Number(n.into()))
            .collect(),
    )
}

fn floats(value: &Value) -> Vec<f32> {
    rows(value).into_iter().map(length).collect()
}

fn float_list(values: Vec<f32>) -> Value {
    list(
        values
            .into_iter()
            .map(|n| Value::Number(n.into()))
            .collect(),
    )
}

fn bool_list(values: Vec<bool>) -> Value {
    list(values.into_iter().map(Value::Bool).collect())
}

fn number_of(n: impl Into<f64>) -> Value {
    Value::Number(n.into())
}

/// Plain `(value, disabled)` pairs of a `RadioItem` or `ListItem` model.
fn value_disabled(value: &Value) -> Vec<(String, bool)> {
    rows(value)
        .iter()
        .map(|item| {
            (
                text(field(item, "value")).to_string(),
                flag(field(item, "disabled")),
            )
        })
        .collect()
}

/// Plain `(value, label)` pairs of a `SelectItem` model.
fn value_label(value: &Value) -> Vec<(String, String)> {
    rows(value)
        .iter()
        .map(|item| {
            (
                text(field(item, "value")).to_string(),
                text(field(item, "label")).to_string(),
            )
        })
        .collect()
}

fn colour_of(value: Value) -> Option<slint::Color> {
    match value {
        Value::Brush(slint::Brush::SolidColor(colour)) => Some(colour),
        _ => None,
    }
}

/// A `TagItem` list as `(label, value)` pairs.
fn tag_pairs(value: &Value) -> Vec<(String, String)> {
    rows(value)
        .iter()
        .map(|tag| {
            (
                text(field(tag, "label")).to_string(),
                text(field(tag, "value")).to_string(),
            )
        })
        .collect()
}

fn tag_values(tags: Vec<(String, String)>) -> Value {
    list(
        tags.into_iter()
            .map(|(label, value)| {
                record([
                    ("label", Value::String(label.into())),
                    ("value", Value::String(value.into())),
                ])
            })
            .collect(),
    )
}

/// A `SplitterPanel` list, padded to `count` panels as the splitter's own rules do.
fn splitter_rules(value: &Value, count: i32) -> Vec<splitter::Panel> {
    let given: Vec<splitter::Panel> = rows(value)
        .iter()
        .map(|p| splitter::Panel {
            min: text(field(p, "min")).to_string(),
            max: text(field(p, "max")).to_string(),
            resizable: flag(field(p, "resizable")),
            collapsible: flag(field(p, "collapsible")),
            collapsible_min: text(field(p, "collapsible-min")).to_string(),
            collapsed: flag(field(p, "collapsed")),
        })
        .collect();
    splitter::pad(given, count.max(0) as usize)
}

/// A table row's plain fields (the rules read the cells, the id, the disabled flag and the icon).
#[derive(Clone)]
struct TableRow {
    id: String,
    cells: Vec<String>,
    disabled: bool,
    icon: String,
}

fn table_rows(value: &Value) -> Vec<TableRow> {
    rows(value)
        .iter()
        .map(|r| TableRow {
            id: text(field(r, "id")).to_string(),
            cells: strings(&field(r, "cells")),
            disabled: flag(field(r, "disabled")),
            icon: text(field(r, "icon")).to_string(),
        })
        .collect()
}

/// The column ids of a `TableColumn` list, in order.
fn column_ids(value: &Value) -> Vec<String> {
    rows(value)
        .iter()
        .map(|c| text(field(c, "id")).to_string())
        .collect()
}

/// The `headers` of a `TableColumn` list, in order.
fn column_headers(value: &Value) -> Vec<String> {
    rows(value)
        .iter()
        .map(|c| text(field(c, "header")).to_string())
        .collect()
}

fn cell_texts(row: &TableRow) -> Vec<String> {
    row.cells.clone()
}

/// The sort keys of a `TableSort` list, as (column id, descending) pairs.
fn sort_keys(value: &Value) -> Vec<(String, bool)> {
    rows(value)
        .iter()
        .map(|s| {
            (
                text(field(s, "column")).to_string(),
                flag(field(s, "descending")),
            )
        })
        .collect()
}

/// The numbers of a list of lengths, in order.
fn lengths(value: &Value) -> Vec<f32> {
    rows(value).iter().map(|v| length(v.clone())).collect()
}

/// A list of lengths (px) as the interpreter values.
fn lengths_list(values: Vec<f32>) -> Value {
    list(
        values
            .into_iter()
            .map(|v| number_of(f64::from(v)))
            .collect(),
    )
}

/// Installs the pure callbacks of every `*Model` global the components call (see the note above).
pub fn wire_models(ui: &ComponentInstance) {
    use rimelight_ui_kit::{
        accordion, calendar, chart, chat, checkbox_group, date_format, date_input, form,
        input_menu, input_pin, input_tags, listbox, locale_select, package_managers, radio_nav,
        sidebar, table, tree, video,
    };

    // TreeModel: the visible rows of the flat list, its toggled `expanded`, and the avatar picture.
    on_global(ui, "TreeModel", "rows", |args| {
        let items = rows(&arg(args, 0));
        let open = strings(&arg(args, 1));
        let flat: Vec<tree::FlatNode> = items
            .iter()
            .map(|item| tree::FlatNode {
                depth: int(field(item, "depth")).max(0) as usize,
                expanded: open.contains(&text(field(item, "id")).to_string()),
                has_children: flag(field(item, "has-children")),
            })
            .collect();
        list(
            tree::visible_rows(&flat)
                .into_iter()
                .map(|r| {
                    record([
                        ("node", number_of(r.node as f64)),
                        ("depth", number_of(r.depth as f64)),
                        ("has-children", Value::Bool(r.has_children)),
                        ("expanded", Value::Bool(r.expanded)),
                        (
                            "parent-row",
                            number_of(r.parent_row.map_or(-1.0, |p| p as f64)),
                        ),
                    ])
                })
                .collect(),
        )
    });
    on_global(ui, "TreeModel", "toggled", |args| {
        let open: Vec<slint::SharedString> =
            strings(&arg(args, 0)).into_iter().map(Into::into).collect();
        let next = tree::toggled(&open, text(arg(args, 1)).as_str());
        string_list(next.into_iter().map(|s| s.to_string()).collect())
    });
    on_global(ui, "TreeModel", "avatar-image", |args| {
        Value::Image(tree::avatar_image(text(arg(args, 0)).as_str()))
    });

    on_global(ui, "AccordionModel", "toggled", |args| {
        string_list(accordion::toggled(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        ))
    });

    // ChartModel: the value ceiling, the donut arcs and the colour of a point.
    on_global(ui, "ChartModel", "value-max", |args| {
        let values: Vec<f32> = rows(&arg(args, 0))
            .iter()
            .map(|p| length(field(p, "value")))
            .collect();
        Value::Number(f64::from(chart::value_max(&values)))
    });
    on_global(ui, "ChartModel", "donut-start", |args| {
        let values: Vec<f32> = rows(&arg(args, 0))
            .iter()
            .map(|p| length(field(p, "value")))
            .collect();
        let index = int(arg(args, 1)).max(0) as usize;
        Value::Number(f64::from(chart::donut_arc(&values, index).0))
    });
    on_global(ui, "ChartModel", "donut-span", |args| {
        let values: Vec<f32> = rows(&arg(args, 0))
            .iter()
            .map(|p| length(field(p, "value")))
            .collect();
        let index = int(arg(args, 1)).max(0) as usize;
        Value::Number(f64::from(chart::donut_arc(&values, index).1))
    });
    on_global(ui, "ChartModel", "colour-at", |args| {
        let data = rows(&arg(args, 0));
        let fallback: Vec<slint::Color> = rows(&arg(args, 1))
            .into_iter()
            .filter_map(colour_of)
            .collect();
        let index = int(arg(args, 2)).max(0) as usize;
        let parsed = data
            .get(index)
            .and_then(|p| chart::parse_hex(text(field(p, "color")).as_str()));
        let colour = match parsed {
            Some([r, g, b, a]) => slint::Color::from_argb_u8(a, r, g, b),
            None if fallback.is_empty() => slint::Color::from_argb_u8(0, 0, 0, 0),
            None => fallback[index % fallback.len()],
        };
        Value::Brush(slint::Brush::SolidColor(colour))
    });

    on_global(ui, "DateModel", "format", |args| {
        let options = date_format::DateOptions {
            weekday: text(arg(args, 2)).to_string(),
            year: text(arg(args, 3)).to_string(),
            month: text(arg(args, 4)).to_string(),
            day: text(arg(args, 5)).to_string(),
            hour: text(arg(args, 6)).to_string(),
            minute: text(arg(args, 7)).to_string(),
        };
        Value::String(date_format::format_text(text(arg(args, 0)).as_str(), &options).into())
    });

    on_global(ui, "VideoModel", "embed-url", |args| {
        Value::String(
            video::embed_url(text(arg(args, 0)).as_str())
                .unwrap_or_default()
                .into(),
        )
    });
    on_global(ui, "VideoModel", "thumbnail-url", |args| {
        Value::String(
            video::thumbnail_url(text(arg(args, 0)).as_str())
                .unwrap_or_default()
                .into(),
        )
    });

    on_global(ui, "PackageManagersModel", "command", |args| {
        let manager = text(arg(args, 0)).to_string();
        let cmd_type = text(arg(args, 1)).to_string();
        let pkg = text(arg(args, 2)).to_string();
        let args_text = text(arg(args, 4)).to_string();
        let comment = text(arg(args, 5)).to_string();
        let prefix = text(arg(args, 6)).to_string();
        let options = package_managers::CommandOptions {
            pkg: &pkg,
            dev: flag(arg(args, 3)),
            args: &args_text,
            comment: &comment,
            prefix: &prefix,
        };
        Value::String(package_managers::command(&manager, &cmd_type, &options).into())
    });

    on_global(ui, "InputMenuNav", "toggle", |args| {
        Value::String(
            input_menu::toggle(text(arg(args, 0)).as_str(), text(arg(args, 1)).as_str()).into(),
        )
    });
    on_global(ui, "InputMenuNav", "has", |args| {
        Value::Bool(input_menu::has(
            text(arg(args, 0)).as_str(),
            text(arg(args, 1)).as_str(),
        ))
    });
    on_global(ui, "InputMenuNav", "labels", |args| {
        let options = value_label(&arg(args, 0));
        Value::String(input_menu::labels(&options, text(arg(args, 1)).as_str()).into())
    });

    on_global(ui, "SidebarModel", "rows", |args| {
        let items = rows(&arg(args, 0));
        let nodes: Vec<sidebar::SidebarNode> = items
            .iter()
            .map(|item| {
                let kind = variant_name(field(item, "kind"));
                sidebar::SidebarNode {
                    depth: int(field(item, "depth")).max(0) as usize,
                    collapsible: matches!(kind.as_str(), "heading" | "pinned" | "group"),
                    sub_row: matches!(kind.as_str(), "pinned" | "group"),
                    open: flag(field(item, "open")),
                }
            })
            .collect();
        list(
            sidebar::visible_rows(&nodes)
                .into_iter()
                .map(|r| {
                    record([
                        ("node", number_of(r.node as f64)),
                        ("depth", number_of(r.depth as f64)),
                        ("has-children", Value::Bool(r.has_children)),
                        ("expanded", Value::Bool(r.expanded)),
                        ("indented", Value::Bool(r.indented)),
                    ])
                })
                .collect(),
        )
    });

    // TableModel: the table rules of rimelight_ui_kit::table, one handler per callback of the global. The cells are read
    // from the rows, the columns from the TableColumn list, and the sort keys, filters and spans from their records.
    on_global(ui, "TableModel", "matches", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let ids = column_ids(&arg(args, 1));
        let filters: Vec<(usize, String)> = rows(&arg(args, 3))
            .iter()
            .filter_map(|f| {
                let index = table::column_index(&ids, text(field(f, "column")).as_str());
                usize::try_from(index)
                    .ok()
                    .map(|index| (index, text(field(f, "value")).to_string()))
            })
            .collect();
        int_list(table::matches(
            &rows_,
            |r: &TableRow| cell_texts(r),
            text(arg(args, 2)).as_str(),
            &filters,
        ))
    });
    on_global(ui, "TableModel", "items", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let items = table::list_items(
            &rows_,
            |r: &TableRow| cell_texts(r),
            |r: &TableRow| r.id.clone(),
            &ints(&arg(args, 1)),
            flag(arg(args, 2)),
            int(arg(args, 3)),
            &strings(&arg(args, 4)),
            &strings(&arg(args, 5)),
            (int(arg(args, 6)), int(arg(args, 7))),
            &strings(&arg(args, 8)),
        );
        int_list(items)
    });
    on_global(ui, "TableModel", "pinned-top", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let (top, _) = table::pinned_split(
            &rows_,
            |r: &TableRow| cell_texts(r),
            |r: &TableRow| r.id.clone(),
            &ints(&arg(args, 1)),
            &strings(&arg(args, 2)),
            &strings(&arg(args, 3)),
        );
        int_list(top)
    });
    on_global(ui, "TableModel", "pinned-bottom", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let (_, bottom) = table::pinned_split(
            &rows_,
            |r: &TableRow| cell_texts(r),
            |r: &TableRow| r.id.clone(),
            &ints(&arg(args, 1)),
            &strings(&arg(args, 2)),
            &strings(&arg(args, 3)),
        );
        int_list(bottom)
    });
    on_global(ui, "TableModel", "pinned-rows", |args| {
        int_list(table::pinned_rows(
            flag(arg(args, 0)),
            &ints(&arg(args, 1)),
            &ints(&arg(args, 2)),
        ))
    });
    on_global(ui, "TableModel", "concat-items", |args| {
        int_list(table::concat_items(
            &ints(&arg(args, 0)),
            &ints(&arg(args, 1)),
            &ints(&arg(args, 2)),
        ))
    });
    on_global(ui, "TableModel", "group-values", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let values = table::group_values(
            &rows_,
            |r: &TableRow| cell_texts(r),
            |r: &TableRow| r.id.clone(),
            &ints(&arg(args, 1)),
            int(arg(args, 2)),
            &strings(&arg(args, 3)),
            &strings(&arg(args, 4)),
            (int(arg(args, 5)), int(arg(args, 6))),
        );
        string_list(values)
    });
    on_global(ui, "TableModel", "group-counts", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let counts = table::group_counts(
            &rows_,
            |r: &TableRow| cell_texts(r),
            |r: &TableRow| r.id.clone(),
            &ints(&arg(args, 1)),
            int(arg(args, 2)),
            &strings(&arg(args, 3)),
            &strings(&arg(args, 4)),
            (int(arg(args, 5)), int(arg(args, 6))),
        );
        int_list(counts)
    });
    on_global(ui, "TableModel", "page-count", |args| {
        let rows_ = table_rows(&arg(args, 0));
        number_of(f64::from(table::page_count(
            &rows_,
            |r: &TableRow| cell_texts(r),
            |r: &TableRow| r.id.clone(),
            &ints(&arg(args, 1)),
            &strings(&arg(args, 2)),
            &strings(&arg(args, 3)),
            int(arg(args, 4)),
        )))
    });
    on_global(ui, "TableModel", "column-order", |args| {
        let columns = rows(&arg(args, 0));
        let ids = column_ids(&arg(args, 0));
        let pinnable: Vec<bool> = columns.iter().map(|c| flag(field(c, "pinnable"))).collect();
        let hideable: Vec<bool> = columns.iter().map(|c| flag(field(c, "hideable"))).collect();
        let flags = table::ColumnFlags {
            pinnable: &pinnable,
            hideable: &hideable,
        };
        int_list(table::column_order(
            &ids,
            &strings(&arg(args, 1)),
            &strings(&arg(args, 2)),
            &strings(&arg(args, 3)),
            &strings(&arg(args, 4)),
            &flags,
        ))
    });
    on_global(ui, "TableModel", "is-hidden", |args| {
        Value::Bool(table::is_hidden(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        ))
    });
    on_global(ui, "TableModel", "toggle-hidden", |args| {
        string_list(table::toggle_hidden(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        ))
    });
    on_global(ui, "TableModel", "move-column", |args| {
        string_list(table::move_column(
            &column_ids(&arg(args, 0)),
            &strings(&arg(args, 1)),
            text(arg(args, 2)).as_str(),
            text(arg(args, 3)).as_str(),
        ))
    });
    on_global(ui, "TableModel", "export-csv", |args| {
        let headers = column_headers(&arg(args, 0));
        let cells: Vec<Vec<String>> = table_rows(&arg(args, 1))
            .iter()
            .map(|r| r.cells.clone())
            .collect();
        Value::String(table::export_csv(&headers, &cells).into())
    });
    on_global(ui, "TableModel", "export-json", |args| {
        let headers = column_headers(&arg(args, 0));
        let cells: Vec<Vec<String>> = table_rows(&arg(args, 1))
            .iter()
            .map(|r| r.cells.clone())
            .collect();
        Value::String(table::export_json(&headers, &cells).into())
    });
    on_global(ui, "TableModel", "column-index", |args| {
        number_of(f64::from(table::column_index(
            &column_ids(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        )))
    });
    on_global(ui, "TableModel", "row-index", |args| {
        let ids: Vec<String> = table_rows(&arg(args, 0))
            .iter()
            .map(|row| row.id.clone())
            .collect();
        number_of(f64::from(table::row_index(
            &ids,
            text(arg(args, 1)).as_str(),
        )))
    });
    on_global(ui, "TableModel", "selection", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let ids = table::selection_ids(
            &rows_,
            |r: &TableRow| r.id.clone(),
            |r: &TableRow| r.disabled,
            &ints(&arg(args, 1)),
            &strings(&arg(args, 2)),
            int(arg(args, 3)),
            int(arg(args, 4)),
            flag(arg(args, 5)),
            flag(arg(args, 6)),
        );
        string_list(ids)
    });
    on_global(ui, "TableModel", "any-icon", |args| {
        let rows_ = table_rows(&arg(args, 0));
        Value::Bool(table::any_icon(&rows_, |r: &TableRow| r.icon.clone()))
    });
    on_global(ui, "TableModel", "has-footer", |args| {
        Value::Bool(rows(&arg(args, 0)).iter().any(|c| {
            !text(field(c, "footer")).is_empty() || variant_name(field(c, "aggregation")) != "none"
        }))
    });
    on_global(ui, "TableModel", "sort-next", |args| {
        let current = sort_keys(&arg(args, 0));
        let next = table::sort_next(&current, text(arg(args, 1)).as_str(), flag(arg(args, 2)));
        list(
            next.into_iter()
                .map(|(column, descending)| {
                    record([
                        ("column", Value::String(column.into())),
                        ("descending", Value::Bool(descending)),
                    ])
                })
                .collect(),
        )
    });
    on_global(ui, "TableModel", "sort-direction", |args| {
        let current = sort_keys(&arg(args, 0));
        number_of(f64::from(table::sort_direction(
            &current,
            text(arg(args, 1)).as_str(),
        )))
    });
    on_global(ui, "TableModel", "column-widths", |args| {
        let columns = rows(&arg(args, 0));
        let picked: Vec<Option<&Value>> = ints(&arg(args, 1))
            .iter()
            .map(|&index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|index| columns.get(index))
            })
            .collect();
        let declared: Vec<f32> = picked
            .iter()
            .map(|c| c.map_or(0.0, |c| length(field(c, "width"))))
            .collect();
        let min: Vec<f32> = picked
            .iter()
            .map(|c| c.map_or(0.0, |c| length(field(c, "min-width"))))
            .collect();
        let max: Vec<f32> = picked
            .iter()
            .map(|c| c.map_or(0.0, |c| length(field(c, "max-width"))))
            .collect();
        let widths = table::column_widths(&declared, &min, &max, length(arg(args, 2)));
        lengths_list(widths)
    });
    on_global(ui, "TableModel", "column-pin-counts", |args| {
        let columns = rows(&arg(args, 0));
        let ids = column_ids(&arg(args, 0));
        let pinnable: Vec<bool> = columns.iter().map(|c| flag(field(c, "pinnable"))).collect();
        let hideable: Vec<bool> = columns.iter().map(|c| flag(field(c, "hideable"))).collect();
        let flags = table::ColumnFlags {
            pinnable: &pinnable,
            hideable: &hideable,
        };
        int_list(table::column_pin_counts(
            &ids,
            &strings(&arg(args, 1)),
            &strings(&arg(args, 2)),
            &strings(&arg(args, 3)),
            &flags,
        ))
    });
    on_global(ui, "TableModel", "column-cell-x", |args| {
        let xs = table::column_cell_x(
            &lengths(&arg(args, 0)),
            int(arg(args, 1)).max(0) as usize,
            int(arg(args, 2)).max(0) as usize,
            length(arg(args, 3)),
            length(arg(args, 4)),
        );
        lengths_list(xs)
    });
    on_global(ui, "TableModel", "column-draw-order", |args| {
        int_list(table::column_draw_order(
            int(arg(args, 0)).max(0) as usize,
            int(arg(args, 1)).max(0) as usize,
            int(arg(args, 2)).max(0) as usize,
        ))
    });
    on_global(ui, "TableModel", "column-at", |args| {
        number_of(f64::from(table::column_at(
            &lengths(&arg(args, 0)),
            &lengths(&arg(args, 1)),
            length(arg(args, 2)),
        )))
    });
    on_global(ui, "TableModel", "sum-width", |args| {
        number_of(f64::from(table::total_width(&lengths(&arg(args, 0)))))
    });
    on_global(ui, "TableModel", "span-plan", |args| {
        let columns = rows(&arg(args, 0));
        let display_ids: Vec<String> = ints(&arg(args, 1))
            .iter()
            .filter_map(|&index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|index| columns.get(index))
            })
            .map(|c| text(field(c, "id")).to_string())
            .collect();
        let spans: Vec<(String, i32)> = rows(&arg(args, 2))
            .iter()
            .map(|s| {
                (
                    text(field(s, "column-id")).to_string(),
                    int(field(s, "colspan")),
                )
            })
            .collect();
        int_list(table::span_plan(&display_ids, &spans))
    });
    on_global(ui, "TableModel", "span-widths", |args| {
        lengths_list(table::span_widths(
            &lengths(&arg(args, 0)),
            &ints(&arg(args, 1)),
        ))
    });
    on_global(ui, "TableModel", "column-aggregate", |args| {
        let rows_ = table_rows(&arg(args, 0));
        let column = int(arg(args, 2));
        let values: Vec<String> = ints(&arg(args, 1))
            .iter()
            .filter_map(|&index| {
                usize::try_from(index)
                    .ok()
                    .and_then(|index| rows_.get(index))
            })
            .map(|row| {
                usize::try_from(column)
                    .ok()
                    .and_then(|column| row.cells.get(column).cloned())
                    .unwrap_or_default()
            })
            .collect();
        Value::String(table::aggregate(&values, int(arg(args, 3))).into())
    });

    on_global(ui, "CheckboxGroupModel", "next-value", |args| {
        string_list(checkbox_group::next_value(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
            flag(arg(args, 2)),
            int(arg(args, 3)),
        ))
    });
    on_global(ui, "CheckboxGroupModel", "includes", |args| {
        Value::Bool(checkbox_group::includes(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        ))
    });

    on_global(ui, "ListboxModel", "select", |args| {
        let items = value_disabled(&arg(args, 0));
        string_list(listbox::select(
            &items,
            &strings(&arg(args, 1)),
            int(arg(args, 2)),
            int(arg(args, 3)),
            flag(arg(args, 4)),
            flag(arg(args, 5)),
            flag(arg(args, 6)),
        ))
    });
    on_global(ui, "ListboxModel", "includes", |args| {
        Value::Bool(listbox::includes(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        ))
    });

    on_global(ui, "InputTagsModel", "append", |args| {
        let tags: Vec<(String, String)> = tag_pairs(&arg(args, 0));
        let label = text(arg(args, 1)).to_string();
        tag_values(input_tags::append(&tags, (label.clone(), label)))
    });
    on_global(ui, "InputTagsModel", "remove-at", |args| {
        let tags: Vec<(String, String)> = tag_pairs(&arg(args, 0));
        tag_values(input_tags::remove_at(&tags, int(arg(args, 1))))
    });
    on_global(ui, "InputTagsModel", "values", |args| {
        string_list(
            tag_pairs(&arg(args, 0))
                .into_iter()
                .map(|(_, v)| v)
                .collect(),
        )
    });
    on_global(ui, "InputTagsModel", "trimmed", |args| {
        Value::String(input_tags::trimmed(text(arg(args, 0)).as_str()).into())
    });
    on_global(ui, "InputTagsModel", "more-label", |args| {
        Value::String(input_tags::more_label(text(arg(args, 0)).as_str(), int(arg(args, 1))).into())
    });

    on_global(ui, "InputPinModel", "char-at", |args| {
        Value::String(input_pin::char_at(text(arg(args, 0)).as_str(), int(arg(args, 1))).into())
    });
    on_global(ui, "InputPinModel", "put", |args| {
        Value::String(
            input_pin::put(
                text(arg(args, 0)).as_str(),
                int(arg(args, 1)),
                int(arg(args, 2)),
                text(arg(args, 3)).as_str(),
                int(arg(args, 4)),
            )
            .into(),
        )
    });
    on_global(ui, "InputPinModel", "accepts", |args| {
        Value::Bool(input_pin::accepts(
            text(arg(args, 0)).as_str(),
            int(arg(args, 1)),
        ))
    });
    on_global(ui, "InputPinModel", "is-full", |args| {
        Value::Bool(input_pin::is_full(
            text(arg(args, 0)).as_str(),
            int(arg(args, 1)),
        ))
    });

    on_global(ui, "FileUploadModel", "label", |args| {
        Value::String(
            rimelight_ui_kit::file_upload::label(
                &strings(&arg(args, 0)),
                text(arg(args, 1)).as_str(),
            )
            .into(),
        )
    });
    on_global(ui, "FileUploadModel", "selection", |args| {
        string_list(rimelight_ui_kit::file_upload::selection(
            &strings(&arg(args, 0)),
            flag(arg(args, 1)),
        ))
    });

    // SplitterModel: the sizes, offsets and drag rules of the panels.
    on_global(ui, "SplitterModel", "sizes", |args| {
        let rules = splitter_rules(&arg(args, 1), int(arg(args, 2)));
        float_list(splitter::sizes(
            &strings(&arg(args, 0)),
            &rules,
            length(arg(args, 3)),
        ))
    });
    on_global(ui, "SplitterModel", "offsets", |args| {
        float_list(splitter::offsets(&floats(&arg(args, 0))))
    });
    on_global(ui, "SplitterModel", "percentages", |args| {
        float_list(splitter::percentages(
            &floats(&arg(args, 0)),
            length(arg(args, 1)),
        ))
    });
    on_global(ui, "SplitterModel", "percent-values", |args| {
        string_list(splitter::percent_values(
            &floats(&arg(args, 0)),
            length(arg(args, 1)),
        ))
    });
    on_global(ui, "SplitterModel", "rounded", |args| {
        float_list(splitter::rounded(&floats(&arg(args, 0))))
    });
    on_global(ui, "SplitterModel", "collapsed", |args| {
        bool_list(splitter::collapsed(&splitter_rules(
            &arg(args, 0),
            int(arg(args, 1)),
        )))
    });
    on_global(ui, "SplitterModel", "boundaries", |args| {
        int_list(splitter::boundaries(int(arg(args, 0))))
    });
    on_global(ui, "SplitterModel", "enabled", |args| {
        let rules = splitter_rules(&arg(args, 0), int(arg(args, 1)));
        Value::Bool(splitter::enabled(&rules, int(arg(args, 2))))
    });
    on_global(ui, "SplitterModel", "pair-sizes", |args| {
        let rules = splitter_rules(&arg(args, 1), int(arg(args, 2)));
        float_list(splitter::pair_sizes(
            &floats(&arg(args, 0)),
            &rules,
            length(arg(args, 3)),
            int(arg(args, 4)),
            length(arg(args, 5)),
            flag(arg(args, 6)),
        ))
    });
    on_global(ui, "SplitterModel", "pair-collapsed", |args| {
        let rules = splitter_rules(&arg(args, 1), int(arg(args, 2)));
        bool_list(splitter::pair_collapsed(
            &floats(&arg(args, 0)),
            &rules,
            length(arg(args, 3)),
            int(arg(args, 4)),
            length(arg(args, 5)),
        ))
    });
    on_global(ui, "SplitterModel", "pair-extent", |args| {
        let rules = splitter_rules(&arg(args, 1), int(arg(args, 2)));
        Value::Number(f64::from(splitter::pair_extent(
            &floats(&arg(args, 0)),
            &rules,
            length(arg(args, 3)),
            int(arg(args, 4)),
            flag(arg(args, 5)),
        )))
    });
    on_global(ui, "SplitterModel", "key-step", |args| {
        Value::Number(f64::from(splitter::key_step(
            text(arg(args, 0)).as_str(),
            length(arg(args, 1)),
        )))
    });
    on_global(ui, "SplitterModel", "toggle-target", |args| {
        let rules = splitter_rules(&arg(args, 0), int(arg(args, 1)));
        number_of(f64::from(splitter::toggle_target(
            &rules,
            int(arg(args, 2)),
        )))
    });
    on_global(ui, "SplitterModel", "toggle-ratio", |args| {
        let rules = splitter_rules(&arg(args, 1), int(arg(args, 2)));
        Value::Number(f64::from(splitter::toggle_ratio(
            &floats(&arg(args, 0)),
            &rules,
            length(arg(args, 3)),
            int(arg(args, 4)),
        )))
    });
    on_global(ui, "SplitterModel", "toggle-sizes", |args| {
        let rules = splitter_rules(&arg(args, 1), int(arg(args, 2)));
        float_list(splitter::toggle_sizes(
            &floats(&arg(args, 0)),
            &rules,
            length(arg(args, 3)),
            int(arg(args, 4)),
            length(arg(args, 5)),
        ))
    });
    on_global(ui, "SplitterModel", "remember", |args| {
        float_list(splitter::remember(
            &floats(&arg(args, 0)),
            int(arg(args, 1)),
            length(arg(args, 2)),
        ))
    });

    // RadioNav: the enabled option steps and the index of a value.
    on_global(ui, "RadioNav", "index-of", |args| {
        number_of(f64::from(radio_nav::index_of(
            &value_disabled(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        )))
    });
    on_global(ui, "RadioNav", "first-enabled", |args| {
        number_of(f64::from(radio_nav::first_enabled(
            &value_disabled(&arg(args, 0)),
            flag(arg(args, 1)),
        )))
    });
    on_global(ui, "RadioNav", "next-enabled", |args| {
        number_of(f64::from(radio_nav::next_enabled(
            &value_disabled(&arg(args, 0)),
            int(arg(args, 1)),
            int(arg(args, 2)),
            flag(arg(args, 3)),
        )))
    });

    // InputDateModel: date keys, the month grid's cells and the steps.
    on_global(ui, "InputDateModel", "key-of", |args| {
        number_of(f64::from(date_input::parse_date_key(
            text(arg(args, 0)).as_str(),
        )))
    });
    on_global(ui, "InputDateModel", "text-of", |args| {
        Value::String(date_input::date_text(int(arg(args, 0))).into())
    });
    on_global(ui, "InputDateModel", "today-key", |_| {
        number_of(f64::from(date_input::today_key()))
    });
    on_global(ui, "InputDateModel", "year-of", |args| {
        number_of(f64::from(date_input::year_of(int(arg(args, 0)))))
    });
    on_global(ui, "InputDateModel", "month-of", |args| {
        number_of(f64::from(date_input::month_of(int(arg(args, 0)))))
    });
    on_global(ui, "InputDateModel", "day-of", |args| {
        number_of(f64::from(date_input::day_of(int(arg(args, 0)))))
    });
    on_global(ui, "InputDateModel", "first-of-month", |args| {
        number_of(f64::from(date_input::first_of_month(int(arg(args, 0)))))
    });
    on_global(ui, "InputDateModel", "step-month", |args| {
        number_of(f64::from(date_input::step_month(
            int(arg(args, 0)),
            int(arg(args, 1)),
        )))
    });
    on_global(ui, "InputDateModel", "weekday", |args| {
        number_of(f64::from(date_input::weekday(int(arg(args, 0)))))
    });
    on_global(ui, "InputDateModel", "cell-key", |args| {
        number_of(f64::from(date_input::cell_key(
            int(arg(args, 0)),
            int(arg(args, 1)),
            int(arg(args, 2)),
        )))
    });
    on_global(ui, "InputDateModel", "index-of", |args| {
        number_of(f64::from(date_input::index_of(
            int(arg(args, 0)),
            int(arg(args, 1)),
            int(arg(args, 2)),
        )))
    });
    on_global(ui, "InputDateModel", "cells", |args| {
        list(
            date_input::cells(
                int(arg(args, 0)),
                int(arg(args, 1)),
                int(arg(args, 2)),
                int(arg(args, 3)),
                int(arg(args, 4)),
                int(arg(args, 5)),
            )
            .into_iter()
            .map(|c| {
                record([
                    ("day", number_of(f64::from(c.day))),
                    ("in-month", Value::Bool(c.in_month)),
                    ("today", Value::Bool(c.today)),
                    ("selected", Value::Bool(c.selected)),
                    ("in-range", Value::Bool(c.in_range)),
                ])
            })
            .collect(),
        )
    });

    on_global(ui, "InputTimeModel", "key-of", |args| {
        number_of(f64::from(date_input::parse_time_key(
            text(arg(args, 0)).as_str(),
        )))
    });
    on_global(ui, "InputTimeModel", "text-of", |args| {
        Value::String(date_input::time_text(int(arg(args, 0))).into())
    });

    // CalendarModel: the cells, ranges, headings and labels of the calendar.
    on_global(ui, "CalendarModel", "key-of", |args| {
        number_of(f64::from(date_input::parse_date_key(
            text(arg(args, 0)).as_str(),
        )))
    });
    on_global(ui, "CalendarModel", "text-of", |args| {
        Value::String(date_input::date_text(int(arg(args, 0))).into())
    });
    on_global(ui, "CalendarModel", "today-key", |_| {
        number_of(f64::from(date_input::today_key()))
    });
    on_global(ui, "CalendarModel", "year-of", |args| {
        number_of(f64::from(date_input::year_of(int(arg(args, 0)))))
    });
    on_global(ui, "CalendarModel", "month-of", |args| {
        number_of(f64::from(date_input::month_of(int(arg(args, 0)))))
    });
    on_global(ui, "CalendarModel", "first-of-month", |args| {
        number_of(f64::from(date_input::first_of_month(int(arg(args, 0)))))
    });
    on_global(ui, "CalendarModel", "step-month", |args| {
        number_of(f64::from(date_input::step_month(
            int(arg(args, 0)),
            int(arg(args, 1)),
        )))
    });
    on_global(ui, "CalendarModel", "index-of", |args| {
        number_of(f64::from(calendar::index_of(
            int(arg(args, 0)),
            int(arg(args, 1)),
            int(arg(args, 2)),
        )))
    });
    on_global(ui, "CalendarModel", "week-number", |args| {
        Value::String(
            calendar::week_number(int(arg(args, 0)), int(arg(args, 1)))
                .to_string()
                .into(),
        )
    });
    on_global(ui, "CalendarModel", "rows", |args| {
        number_of(f64::from(calendar::rows_in_month(
            int(arg(args, 0)),
            int(arg(args, 1)),
        )))
    });
    on_global(ui, "CalendarModel", "heading", |args| {
        Value::String(calendar::heading(int(arg(args, 0)), int(arg(args, 1))).into())
    });
    on_global(ui, "CalendarModel", "cell-label", |args| {
        Value::String(calendar::cell_label(int(arg(args, 0)), int(arg(args, 1))).into())
    });
    on_global(ui, "CalendarModel", "weekday-label", |args| {
        Value::String(calendar::weekday_label(int(arg(args, 0)), int(arg(args, 1))).into())
    });
    on_global(ui, "CalendarModel", "date-at", |args| {
        number_of(f64::from(calendar::key_at(
            int(arg(args, 0)),
            int(arg(args, 1)),
            int(arg(args, 2)),
            int(arg(args, 3)),
        )))
    });
    on_global(ui, "CalendarModel", "indices", |args| {
        int_list((0..int(arg(args, 0)).max(0)).collect())
    });
    on_global(ui, "CalendarModel", "keys-of", |args| {
        int_list(calendar::keys(&strings(&arg(args, 0))))
    });
    on_global(ui, "CalendarModel", "toggle", |args| {
        string_list(calendar::toggle(
            &strings(&arg(args, 0)),
            text(arg(args, 1)).as_str(),
        ))
    });
    on_global(ui, "CalendarModel", "range-allowed", |args| {
        Value::Bool(calendar::range_allowed(
            int(arg(args, 0)),
            int(arg(args, 1)),
            int(arg(args, 2)),
            flag(arg(args, 3)),
            &ints(&arg(args, 4)),
        ))
    });
    on_global(ui, "CalendarModel", "cells", |args| {
        let selected = ints(&arg(args, 3));
        let disabled = ints(&arg(args, 9));
        let unavailable = ints(&arg(args, 10));
        let limits = calendar::Limits {
            today: int(arg(args, 6)),
            min: int(arg(args, 7)),
            max: int(arg(args, 8)),
            disabled: &disabled,
            unavailable: &unavailable,
        };
        list(
            calendar::cells(
                calendar::View::from_index(int(arg(args, 0))),
                int(arg(args, 1)),
                int(arg(args, 2)),
                &selected,
                int(arg(args, 4)),
                int(arg(args, 5)),
                &limits,
            )
            .into_iter()
            .map(|c| {
                record([
                    ("date", Value::String(date_input::date_text(c.key).into())),
                    ("selected", Value::Bool(c.selected)),
                    ("today", Value::Bool(c.today)),
                    ("in-month", Value::Bool(c.in_month)),
                    ("disabled", Value::Bool(c.disabled)),
                    ("unavailable", Value::Bool(c.unavailable)),
                ])
            })
            .collect(),
        )
    });

    // LocaleSelectorModel: each locale as a select option, labelled as the locale names itself.
    on_global(ui, "LocaleSelectorModel", "items", |args| {
        list(
            rows(&arg(args, 0))
                .iter()
                .map(|item| {
                    let code = text(field(item, "code")).to_string();
                    let label = locale_select::locale_label(
                        text(field(item, "label")).as_str(),
                        code.as_str(),
                    );
                    select_option_copy_of(&label, &code)
                })
                .collect(),
        )
    });

    on_global(ui, "ChatPromptModel", "submitted-text", |args| {
        Value::String(
            chat::submitted_text(text(arg(args, 0)).as_str())
                .unwrap_or_default()
                .into(),
        )
    });

    // FormValues: the values of the named controls, and their setters.
    on_global(ui, "FormValues", "collect", |_| {
        list(
            form::values()
                .into_iter()
                .map(|(name, value)| {
                    record([
                        ("name", Value::String(name.into())),
                        ("value", Value::String(value.into())),
                    ])
                })
                .collect(),
        )
    });
    on_global(ui, "FormValues", "set-field", |args| {
        form::set_field(text(arg(args, 0)).as_str(), text(arg(args, 1)).as_str());
        Value::Void
    });
    on_global(ui, "FormValues", "set-field-list", |args| {
        form::set_field_list(text(arg(args, 0)).as_str(), &strings(&arg(args, 1)));
        Value::Void
    });
    on_global(ui, "FormValues", "clear-field", |args| {
        form::clear_field(text(arg(args, 0)).as_str());
        Value::Void
    });
}

/// A `SelectItem` value for a locale, with its fields in the markup's order.
fn select_option_copy_of(label: &str, value: &str) -> Value {
    record([
        ("label", Value::String(label.into())),
        ("value", Value::String(value.into())),
        ("disabled", Value::Bool(false)),
        ("icon", Value::String("".into())),
        ("badge", Value::String("".into())),
        ("group", Value::String("".into())),
        ("avatar", Value::Image(Image::default())),
    ])
}

// The Ui and Router globals (decision 4.3, the utility language). The resolver is `rimelight_ui_kit::ui`.

fn flag_field(value: &Value, name: &str) -> bool {
    flag(field(value, name))
}

fn length_field(value: &Value, name: &str) -> f32 {
    length(field(value, name))
}

/// The `UiState` struct value as the resolver's state: one flag per `STATES` entry, read by its `ui_state` field name.
fn ui_state(value: &Value) -> kit::State {
    let flags: Vec<bool> = STATES
        .iter()
        .map(|state| flag_field(value, state.ui_state))
        .collect();
    kit::State::from_flags(&flags)
}

/// The `UiEnv` struct value as the resolver's environment.
fn ui_env(value: &Value) -> kit::Env {
    kit::Env {
        dark: flag_field(value, "dark"),
        zoom: length_field(value, "zoom"),
        text_scale: length_field(value, "text-scale"),
        viewport_width: length_field(value, "viewport-width"),
        reduced_motion: flag_field(value, "reduced-motion"),
    }
}

/// A colour field (`color` in the markup) as a solid brush value.
fn colour_value(colour: slint::Color) -> Value {
    Value::Brush(slint::Brush::SolidColor(colour))
}

/// A length, a float or a count as a number value.
fn real(n: f32) -> Value {
    Value::Number(f64::from(n))
}

fn align_name(align: &kit::Align) -> &'static str {
    match align {
        kit::Align::Start => "start",
        kit::Align::Center => "center",
        kit::Align::End => "end",
        kit::Align::Stretch => "stretch",
        kit::Align::SpaceBetween => "space-between",
        kit::Align::SpaceAround => "space-around",
        kit::Align::SpaceEvenly => "space-evenly",
    }
}

/// The `CursorKind` variant of a resolved cursor name, as `ui_wire!` maps it.
fn cursor_name(cursor: &str) -> &'static str {
    match cursor {
        "arrow" | "default" => "arrow",
        "pointer" => "pointer",
        "wait" => "wait",
        "text" => "text",
        "move" => "move",
        "help" => "help",
        "not-allowed" => "not-allowed",
        "none" => "hidden",
        "grab" => "grab",
        "grabbing" => "grabbing",
        "crosshair" => "crosshair",
        "col-resize" => "col-resize",
        "row-resize" => "row-resize",
        "ew-resize" => "ew-resize",
        "ns-resize" => "ns-resize",
        _ => "auto",
    }
}

/// The `BoxStyle` struct value (every field of `ui.slint`, in its names).
fn box_value(s: &kit::BoxStyle) -> Value {
    record([
        ("background", colour_value(s.background)),
        ("border-color", colour_value(s.border_color)),
        ("border-width", real(s.border_width)),
        ("border-width-top", real(s.border_sides[0])),
        ("border-width-right", real(s.border_sides[1])),
        ("border-width-bottom", real(s.border_sides[2])),
        ("border-width-left", real(s.border_sides[3])),
        ("radius-top-left", real(s.radius_top_left)),
        ("radius-top-right", real(s.radius_top_right)),
        ("radius-bottom-left", real(s.radius_bottom_left)),
        ("radius-bottom-right", real(s.radius_bottom_right)),
        ("padding-left", real(s.padding_left)),
        ("padding-top", real(s.padding_top)),
        ("padding-right", real(s.padding_right)),
        ("padding-bottom", real(s.padding_bottom)),
        ("margin-top", real(s.margin[0])),
        ("margin-right", real(s.margin[1])),
        ("margin-bottom", real(s.margin[2])),
        ("margin-left", real(s.margin[3])),
        ("spacing", real(s.spacing)),
        ("fill-width", Value::Bool(s.fill_width)),
        ("fill-height", Value::Bool(s.fill_height)),
        ("width", real(s.width)),
        ("height", real(s.height)),
        ("width-fraction", real(s.width_fraction)),
        ("height-fraction", real(s.height_fraction)),
        ("min-width", real(s.min_width)),
        ("min-height", real(s.min_height)),
        ("max-width", real(s.max_width)),
        ("max-height", real(s.max_height)),
        ("aspect-ratio", real(s.aspect_ratio)),
        ("outline-color", colour_value(s.outline_color)),
        ("outline-width", real(s.outline_width)),
        ("outline-offset", real(s.outline_offset)),
        ("ring-offset-color", colour_value(s.ring_offset_color)),
        ("shadow-color", colour_value(s.shadow_color)),
        ("shadow-blur", real(s.shadow_blur)),
        ("shadow-offset-y", real(s.shadow_offset_y)),
        ("shadow-spread", real(s.shadow_spread)),
        ("opacity", real(s.opacity)),
        ("visible", Value::Bool(s.visible)),
        (
            "alignment",
            enumeration("LayoutAlignment", align_name(&s.alignment)),
        ),
        (
            "cross-alignment",
            enumeration("LayoutAlignment", align_name(&s.cross_alignment)),
        ),
        ("column", Value::Bool(s.column)),
        ("flex-grow", real(s.flex_grow)),
        ("flex-shrink", real(s.flex_shrink)),
        ("flex-basis", real(s.flex_basis)),
        ("flex-basis-fraction", real(s.flex_basis_fraction)),
        ("clip-x", Value::Bool(s.clip_x)),
        ("clip-y", Value::Bool(s.clip_y)),
        ("z-index", Value::Number(f64::from(s.z_index))),
        ("pointer-events", Value::Bool(s.pointer_events)),
        ("cursor", enumeration("CursorKind", cursor_name(s.cursor))),
        ("translate-x", real(s.translate[0])),
        ("translate-y", real(s.translate[1])),
        ("translate-fraction-x", real(s.translate_fraction[0])),
        ("translate-fraction-y", real(s.translate_fraction[1])),
        ("scale", real(s.scale)),
        ("rotate", real(s.rotate)),
        ("transform-origin-x", real(s.transform_origin[0])),
        ("transform-origin-y", real(s.transform_origin[1])),
        ("backdrop-blur", real(s.backdrop_blur)),
        ("fill", colour_value(s.fill)),
        ("stroke", colour_value(s.stroke)),
        ("stroke-width", real(s.stroke_width)),
    ])
}

/// The `UiTextStyle` struct value (every field of `ui.slint`, in its names).
fn text_value(s: &kit::TextStyle) -> Value {
    let wrap = match s.wrap {
        kit::Wrap::NoWrap => "no-wrap",
        kit::Wrap::WordWrap => "word-wrap",
    };
    let overflow = match s.overflow {
        kit::Overflow::Clip => "clip",
        kit::Overflow::Elide => "elide",
    };
    let align = match s.horizontal_alignment {
        kit::TextAlign::Left => "left",
        kit::TextAlign::Center => "center",
        kit::TextAlign::Right => "right",
    };
    record([
        ("color", colour_value(s.color)),
        ("font-size", real(s.font_size)),
        ("font-weight", Value::Number(f64::from(s.font_weight))),
        ("font-family", Value::String(s.font_family.into())),
        ("font-italic", Value::Bool(s.italic)),
        ("letter-spacing", real(s.letter_spacing)),
        ("line-height", real(s.line_height)),
        ("wrap", enumeration("TextWrap", wrap)),
        ("overflow", enumeration("TextOverflow", overflow)),
        ("line-clamp", Value::Number(f64::from(s.line_clamp))),
        ("uppercase", Value::Bool(s.uppercase)),
        ("lowercase", Value::Bool(s.lowercase)),
        ("capitalize", Value::Bool(s.capitalize)),
        ("underline", Value::Bool(s.underline)),
        ("line-through", Value::Bool(s.line_through)),
        (
            "horizontal-alignment",
            enumeration("TextHorizontalAlignment", align),
        ),
        ("visible", Value::Bool(s.visible)),
    ])
}

/// Installs `Ui.box`, `Ui.text` (the resolver) and `Router.navigate` (prints the href to stderr). `viewport_width` and
/// `viewport_height` are the story frame's size in logical px, written to `Ui.viewport-width` (for the `sm:`/`md:`/`lg:`
/// breakpoints) and `Ui.viewport-height` (for popups that flip and clamp).
pub fn wire_ui(ui: &ComponentInstance, viewport_width: f32, viewport_height: f32) {
    on_global(ui, "Ui", "box", |args| {
        let component = text(arg(args, 0));
        let slot = text(arg(args, 1));
        let variants = text(arg(args, 2));
        let extra = text(arg(args, 3));
        let style = kit::resolve_box(
            component.as_str(),
            slot.as_str(),
            variants.as_str(),
            extra.as_str(),
            &ui_state(&arg(args, 4)),
            &ui_state(&arg(args, 5)),
            &ui_env(&arg(args, 6)),
        );
        box_value(&style)
    });
    on_global(ui, "Ui", "text", |args| {
        let component = text(arg(args, 0));
        let slot = text(arg(args, 1));
        let variants = text(arg(args, 2));
        let extra = text(arg(args, 3));
        let style = kit::resolve_text(
            component.as_str(),
            slot.as_str(),
            variants.as_str(),
            extra.as_str(),
            &ui_state(&arg(args, 4)),
            &ui_state(&arg(args, 5)),
            &ui_env(&arg(args, 6)),
        );
        text_value(&style)
    });
    on_global(ui, "Router", "navigate", |args| {
        eprintln!("navigate: {}", text(arg(args, 0)));
        Value::Void
    });
    if let Err(e) = ui.set_global_property(
        "Ui",
        "viewport-width",
        Value::Number(f64::from(viewport_width)),
    ) {
        panic!("Ui.viewport-width: {e}");
    }
    if let Err(e) = ui.set_global_property(
        "Ui",
        "viewport-height",
        Value::Number(f64::from(viewport_height)),
    ) {
        panic!("Ui.viewport-height: {e}");
    }
}

/// A dotted key of the locale table as its Slint name (`chat-messages.label` is `chat-messages-label`, the generator's rule).
fn ui_string_name(key: &str) -> String {
    key.split('.')
        .map(|part| {
            let mut out = String::new();
            let mut prev: Option<char> = None;
            for c in part.chars() {
                if c.is_ascii_uppercase()
                    && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
                {
                    out.push('-');
                }
                out.push(c.to_ascii_lowercase());
                prev = Some(c);
            }
            out
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// The `UiStrings` global: every built-in string of `rimelight_design::ui_data::UI_STRINGS`, in English or Portuguese.
pub fn wire_ui_strings(ui: &ComponentInstance, portuguese: bool) {
    for (key, en, pt) in rimelight_design::ui_data::UI_STRINGS {
        let name = ui_string_name(key);
        let text = if portuguese { *pt } else { *en };
        if let Err(e) = ui.set_global_property("UiStrings", &name, Value::String(text.into())) {
            panic!("UiStrings.{name}: {e}");
        }
    }
}

// Menu and ContextMenu (S7).

/// The kind of a Slint item as the rules see it: a `separator` or a `group` (a heading), and otherwise an action, which
/// is a submenu when another item names its id as `parent`. `all` is every item of the list.
fn menu_kind_of(item: &Value, all: &[Value]) -> menu::Kind {
    match variant_name(field(item, "kind")).as_str() {
        "separator" => menu::Kind::Separator,
        "group" => menu::Kind::Heading,
        _ => {
            let id = text(field(item, "id")).to_string();
            if !id.is_empty()
                && all
                    .iter()
                    .any(|other| text(field(other, "parent")).as_str() == id)
            {
                menu::Kind::Submenu
            } else {
                menu::Kind::Item
            }
        }
    }
}

/// The Slint items (the markup's `MenuItem` values) as the rules see them.
fn menu_entries(value: &Value) -> Vec<menu::Entry> {
    let all = rows(value);
    all.iter()
        .map(|item| menu::Entry {
            id: text(field(item, "id")).to_string(),
            kind: menu_kind_of(item, &all),
            disabled: flag(field(item, "disabled")),
            parent: text(field(item, "parent")).to_string(),
        })
        .collect()
}

/// The Slint items as the width estimate sees them.
fn width_entries(value: &Value) -> Vec<menu::WidthEntry> {
    let all = rows(value);
    all.iter()
        .map(|item| menu::WidthEntry {
            kind: menu_kind_of(item, &all),
            label_chars: text(field(item, "label")).chars().count(),
            child: !text(field(item, "parent")).is_empty(),
            shortcut_chars: text(field(item, "shortcut")).chars().count(),
        })
        .collect()
}

/// The visible rows the markup passes back (`MenuRow` values) as the rules see them.
fn menu_rows(value: &Value) -> Vec<menu::Row> {
    rows(value)
        .iter()
        .map(|row| menu::Row {
            index: int(field(row, "index")),
            depth: int(field(row, "depth")),
            expanded: flag(field(row, "expanded")),
            submenu: flag(field(row, "submenu")),
        })
        .collect()
}

/// A visible row as the markup's `MenuRow` value.
fn menu_row_value(row: menu::Row) -> Value {
    record([
        ("index", Value::Number(row.index.into())),
        ("depth", Value::Number(row.depth.into())),
        ("expanded", Value::Bool(row.expanded)),
        ("submenu", Value::Bool(row.submenu)),
    ])
}

/// True when some item has an icon or a check mark, so the list keeps one leading column for all its rows.
fn has_leading(items: &Value) -> bool {
    rows(items).iter().any(|item| {
        !text(field(item, "icon")).is_empty()
            || variant_name(field(item, "mark")) != "none"
            || variant_name(field(item, "checked")) == "checked"
    })
}

/// The `MenuNav` callbacks, answered by `rimelight_ui_kit::menu`.
pub fn wire_menu(ui: &ComponentInstance) {
    const NAV: &str = "MenuNav";
    on_global(ui, NAV, "flatten", |args| {
        let items = menu_entries(&arg(args, 0));
        let expanded = text(arg(args, 1));
        list(
            menu::flatten(&items, expanded.as_str())
                .into_iter()
                .map(menu_row_value)
                .collect(),
        )
    });
    on_global(ui, NAV, "next-row", |args| {
        let items = menu_entries(&arg(args, 0));
        let visible = menu_rows(&arg(args, 1));
        let next = menu::next_row(&items, &visible, int(arg(args, 2)), int(arg(args, 3)));
        Value::Number(next.into())
    });
    on_global(ui, NAV, "row-of-id", |args| {
        let items = menu_entries(&arg(args, 0));
        let visible = menu_rows(&arg(args, 1));
        let id = text(arg(args, 2));
        Value::Number(menu::row_of_id(&items, &visible, id.as_str()).into())
    });
    on_global(ui, NAV, "first-child-row", |args| {
        let items = menu_entries(&arg(args, 0));
        let visible = menu_rows(&arg(args, 1));
        Value::Number(menu::first_child_row(&items, &visible, int(arg(args, 2))).into())
    });
    on_global(ui, NAV, "list-height", |args| {
        let items = menu_entries(&arg(args, 0));
        let visible = menu_rows(&arg(args, 1));
        let height =
            menu::list_height(&items, &visible, length(arg(args, 2)), length(arg(args, 3)));
        Value::Number(height.into())
    });
    on_global(ui, NAV, "is-submenu", |args| {
        let all = menu_entries(&arg(args, 0));
        let index = int(arg(args, 1));
        Value::Bool(
            usize::try_from(index)
                .ok()
                .and_then(|at| all.get(at))
                .is_some_and(|entry| entry.kind == menu::Kind::Submenu),
        )
    });
    on_global(ui, NAV, "has-leading", |args| {
        Value::Bool(has_leading(&arg(args, 0)))
    });
    on_global(ui, NAV, "fit-width", |args| {
        let width = menu::fit_width(
            &width_entries(&arg(args, 0)),
            flag(arg(args, 1)),
            length(arg(args, 2)),
            length(arg(args, 3)),
            length(arg(args, 4)),
            length(arg(args, 5)),
            length(arg(args, 6)),
        );
        Value::Number(width.into())
    });
}

/// The `LayerStack` callbacks of one window, answered by `rimelight_ui_kit::layer_stack`. The beat is advanced by a timer
/// that runs only while a layer is registered; the timer is kept alive by the callbacks that hold it.
pub fn wire_layers(ui: &ComponentInstance) {
    use rimelight_ui_kit::layer_stack::LayerTable;
    use std::cell::RefCell;
    use std::rc::Rc;

    const STACK: &str = "LayerStack";
    let table = Rc::new(RefCell::new(LayerTable::default()));
    let timer = Rc::new(slint::Timer::default());

    let keys = Rc::clone(&table);
    on_global(ui, STACK, "next-key", move |_| {
        Value::String(keys.borrow_mut().fresh_key().into())
    });

    let reports = Rc::clone(&table);
    let running = Rc::clone(&timer);
    on_global(ui, STACK, "report", move |args| {
        reports.borrow_mut().report(
            text(arg(args, 0)).as_str(),
            flag(arg(args, 1)),
            int(arg(args, 2)),
            length(arg(args, 3)),
            int(arg(args, 4)),
        );
        if !running.running() {
            running.restart();
        }
        Value::Void
    });

    let tops = Rc::clone(&table);
    on_global(ui, STACK, "top-of", move |args| {
        Value::Number(f64::from(tops.borrow().top_of(text(arg(args, 0)).as_str())))
    });
    on_global(ui, STACK, "hidden", |args| {
        Value::Bool(rimelight_ui_kit::layer_stack::hidden(
            length(arg(args, 0)),
            flag(arg(args, 1)),
        ))
    });

    let weak = ui.as_weak();
    let timer_weak = Rc::downgrade(&timer);
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(100),
        move || {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            let (beat, empty) = {
                let mut table = table.borrow_mut();
                (table.tick(), table.is_empty())
            };
            if let Err(e) = ui.set_global_property(STACK, "beat", Value::Number(f64::from(beat))) {
                panic!("{STACK}.beat: {e}");
            }
            if empty && let Some(timer) = timer_weak.upgrade() {
                timer.stop();
            }
        },
    );
    timer.stop();
}

// Command palette (S9.3). The palette filters, moves the highlight and picks its own rows (CommandPalette, rimelight_ui).
// The gallery fills its rows from the sample pages and answers `select(value)` with the route of the picked row.

/// One `CommandItem` row of the palette: the page's route is its `value`.
fn palette_value(entry: &palette::Entry) -> Value {
    record([
        ("value", Value::String(entry.route.as_str().into())),
        ("label", Value::String(entry.title.into())),
        ("icon", Value::String("".into())),
        ("description", Value::String("".into())),
        ("route", Value::String(entry.route.as_str().into())),
        ("category", Value::String("".into())),
        ("group", Value::String("".into())),
        ("kbds", list(Vec::new())),
        ("disabled", Value::Bool(false)),
    ])
}

/// The palette rows for a query: the entries it matches, in order.
fn palette_rows(query: &str, all: &[palette::Entry]) -> Vec<Value> {
    palette::filter(query, all)
        .into_iter()
        .map(|index| palette_value(&all[index]))
        .collect()
}

/// Fills the palette with the sample pages and answers its callbacks: a query refilters the rows, and a pick (Enter or a
/// click, `select(value)`) and Escape (`update-open(false)`) report the result in `palette-result`.
pub fn wire_palette(ui: &ComponentInstance) {
    let all = sample::palette_entries();
    set(ui, "palette-rows", list(palette_rows("", &all)));

    let weak = ui.as_weak();
    on(ui, "palette-query-changed", move |args| {
        if let Some(ui) = weak.upgrade() {
            set(
                &ui,
                "palette-rows",
                list(palette_rows(text(arg(args, 0)).as_str(), &all)),
            );
        }
        Value::Void
    });

    let weak = ui.as_weak();
    on(ui, "palette-pick", move |args| {
        if let Some(ui) = weak.upgrade() {
            // The picked row's value is its route; an unknown value changes nothing.
            let value = text(arg(args, 0));
            set(
                &ui,
                "palette-result",
                Value::String(format!("Opened {}", value.as_str()).into()),
            );
        }
        Value::Void
    });

    let weak = ui.as_weak();
    on(ui, "palette-close", move |_| {
        if let Some(ui) = weak.upgrade() {
            set(&ui, "palette-result", Value::String("Closed".into()));
        }
        Value::Void
    });
}

/// The Lucide icon `name` from the window's own `Icons` global. An unknown name draws nothing.
fn icon(ui: &ComponentInstance, name: &str) -> Image {
    ui.get_global_property("Icons", name)
        .map(image)
        .unwrap_or_default()
}

/// One sample sidebar row as the markup's `SidebarItem` value. A heading has no icon and is open.
fn sidebar_row(row: &sample::Row) -> Value {
    let heading = row.icon.is_none();
    record([
        ("label", Value::String(row.label.into())),
        ("icon", Value::String(row.icon.unwrap_or_default().into())),
        ("badge", Value::String("".into())),
        ("active", Value::Bool(false)),
        ("open", Value::Bool(heading)),
        (
            "kind",
            enumeration("SidebarItemKind", if heading { "heading" } else { "page" }),
        ),
        ("depth", Value::Number(1.0)),
        ("count", Value::Number(row.count.into())),
        ("status", enumeration("SidebarItemStatus", "none")),
        ("bold", Value::Bool(false)),
        ("leading", enumeration("SidebarItemLeading", "none")),
        ("image", Value::Image(Image::default())),
        ("initials", Value::String("".into())),
        ("private", Value::Bool(false)),
        ("people", Value::Number(0.0)),
    ])
}

/// Fills the rail and its badges from the sample areas, shows the first area (or Projects for the `projects` variant),
/// and wires the rail click to [`show_area`].
pub fn wire_shell(ui: &ComponentInstance, variant: usize) {
    let areas = sample::areas();
    let rail = areas
        .iter()
        .map(|area| {
            record([
                ("label", Value::String(area.title.into())),
                ("icon", Value::Image(icon(ui, area.icon))),
            ])
        })
        .collect();
    set(ui, "shell-rail", list(rail));
    // Mock counts per area; an area without a work queue has no badge (count 0, empty text and noun).
    let badges = areas
        .iter()
        .map(|area| match area.noun {
            Some(noun) => record([
                ("count", number(area.count as usize)),
                ("text", Value::String(badge::badge_text(area.count).into())),
                ("noun", Value::String(noun.into())),
            ]),
            None => record([
                ("count", number(0)),
                ("text", Value::String("".into())),
                ("noun", Value::String("".into())),
            ]),
        })
        .collect();
    set(ui, "shell-badges", list(badges));

    let start = if variant == 1 {
        areas
            .iter()
            .position(|a| a.title == "Projects")
            .unwrap_or(0)
    } else {
        0
    };
    show_area(ui, start);

    let weak = ui.as_weak();
    on(ui, "shell-area-picked", move |args| {
        if let Some(ui) = weak.upgrade() {
            show_area(&ui, int(arg(args, 0)).max(0) as usize);
        }
        Value::Void
    });
}

/// Shows area `index` (a rail index): its title and its sidebar rows. An index past the rail shows the first area.
pub fn show_area(ui: &ComponentInstance, index: usize) {
    let areas = sample::areas();
    let area = areas.get(index).unwrap_or(&areas[0]);
    set(ui, "shell-area", number(index));
    set(ui, "shell-title", Value::String(area.title.into()));
    let shown = area.rows.iter().map(sidebar_row).collect();
    set(ui, "shell-rows", list(shown));
}
