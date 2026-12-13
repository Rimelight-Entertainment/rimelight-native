//! The gallery's Rust side on the interpreter: the `SelectNav`, `MenuNav` and `ColorHex` callbacks, the command palette and
//! the shell story. The rules come from `rimelight_ui_kit` (`select`, `menu`, `color`) and `rimelight_shell` (`palette`,
//! `badge`). This file converts the interpreter's values to the rules' plain types and the results back to values. The
//! sample data the palette and the shell show is in [`crate::sample`].

use rimelight_design::ui_data::STATES;
use rimelight_shell::{badge, palette};
use rimelight_ui_kit::{color, menu, select, ui as kit};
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

/// The Slint options (the markup's `SelectOption` values) as the rules see them.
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

/// One option value rebuilt from its fields, as the markup reads it (the six fields of `SelectOption`).
fn select_option_copy(option: &Value) -> Value {
    record([
        ("value", Value::String(text(field(option, "value")))),
        ("label", Value::String(text(field(option, "label")))),
        ("icon", Value::Image(image(field(option, "icon")))),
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
        ("icon", Value::Image(Image::default())),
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

/// Installs `Ui.box`, `Ui.text` (the resolver) and `Router.navigate` (prints the href to stderr). `viewport_width` is
/// the story frame's width in logical px, written to `Ui.viewport-width` for the `sm:`/`md:`/`lg:` breakpoints.
pub fn wire_ui(ui: &ComponentInstance, viewport_width: f32) {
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

// Command palette (S9.3).

fn palette_value(entry: &palette::Entry) -> Value {
    record([
        ("title", Value::String(entry.title.into())),
        ("route", Value::String(entry.route.as_str().into())),
    ])
}

/// The palette rows for a query: the entries it matches, in order.
fn palette_rows(query: &str, all: &[palette::Entry]) -> Vec<Value> {
    palette::filter(query, all)
        .into_iter()
        .map(|index| palette_value(&all[index]))
        .collect()
}

/// Fills the palette with the sample pages and answers its callbacks: a query refilters and resets the highlight to the
/// first row, Up and Down move the highlight, a pick (Enter or a click) and Escape report the result in `palette-result`.
pub fn wire_palette(ui: &ComponentInstance) {
    let all = sample::palette_entries();
    set(ui, "palette-rows", list(palette_rows("", &all)));
    set(ui, "palette-highlight", number(0));

    let weak = ui.as_weak();
    on(ui, "palette-query-changed", move |args| {
        if let Some(ui) = weak.upgrade() {
            let rows = palette_rows(text(arg(args, 0)).as_str(), &all);
            let highlight = if rows.is_empty() { -1 } else { 0 };
            set(&ui, "palette-rows", list(rows));
            set(&ui, "palette-highlight", Value::Number(highlight.into()));
        }
        Value::Void
    });

    let weak = ui.as_weak();
    on(ui, "palette-move", move |args| {
        if let Some(ui) = weak.upgrade() {
            let count = rows(&ui.get_property("palette-rows").unwrap_or_default()).len();
            let highlight = int(ui.get_property("palette-highlight").unwrap_or_default());
            let next = palette::step(highlight, count, int(arg(args, 0)));
            set(&ui, "palette-highlight", Value::Number(next.into()));
        }
        Value::Void
    });

    let weak = ui.as_weak();
    on(ui, "palette-pick", move |args| {
        if let Some(ui) = weak.upgrade() {
            // A pick on no row (an empty result, or a stale index) changes nothing.
            let shown = rows(&ui.get_property("palette-rows").unwrap_or_default());
            if let Some(row) = usize::try_from(int(arg(args, 0)))
                .ok()
                .and_then(|i| shown.get(i))
            {
                let route = text(field(row, "route"));
                set(
                    &ui,
                    "palette-result",
                    Value::String(format!("Opened {route}").into()),
                );
            }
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

// Shell story (S9.1).

/// The Lucide icon `name` from the window's own `Icons` global. An unknown name draws nothing.
fn icon(ui: &ComponentInstance, name: &str) -> Image {
    ui.get_global_property("Icons", name)
        .map(image)
        .unwrap_or_default()
}

/// One sample sidebar row as the markup's `SidebarItem` value. A heading has no icon and is expanded.
fn sidebar_row(ui: &ComponentInstance, row: &sample::Row) -> Value {
    let heading = row.icon.is_none();
    let picture = row.icon.map(|name| icon(ui, name)).unwrap_or_default();
    record([
        ("label", Value::String(row.label.into())),
        ("header", Value::Bool(heading)),
        ("icon", Value::Image(picture)),
        (
            "kind",
            enumeration("SidebarKind", if heading { "heading" } else { "page" }),
        ),
        ("expanded", Value::Bool(heading)),
        ("count", Value::Number(row.count.into())),
        ("status", enumeration("SidebarStatus", "none")),
        ("bold", Value::Bool(false)),
        ("leading", enumeration("SidebarLeading", "none")),
        ("image", Value::Image(Image::default())),
        ("initials", Value::String("".into())),
        ("private", Value::Bool(false)),
        ("people", Value::Number(0.0)),
        ("indented", Value::Bool(false)),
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
    let shown = area.rows.iter().map(|row| sidebar_row(ui, row)).collect();
    set(ui, "shell-rows", list(shown));
}
