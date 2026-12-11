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
///     rimelight_ui_kit::wire_ui!(Ui, UiState, UiEnv, BoxStyle, UiTextStyle, Router, CursorKind);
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
    ($ui:ident, $state:ident, $env:ident, $box_style:ident, $text_style:ident, $router:ident, $cursor:ident $(,)?) => {
        /// Sets `Ui.viewport-width`, `Ui.box`, `Ui.text` (the resolver) and `Router.navigate` (`navigate`) on the window
        /// `component`.
        pub fn install_ui<'a, C>(component: &'a C, navigate: impl Fn(&str) + 'static)
        where
            C: ::slint::ComponentHandle,
            $ui<'a>: ::slint::Global<'a, C>,
            $router<'a>: ::slint::Global<'a, C>,
        {
            let window = ::slint::ComponentHandle::window(component);
            let width = window.size().to_logical(window.scale_factor()).width;
            let ui = <$ui<'a> as ::slint::Global<'a, C>>::get(component);
            ui.set_viewport_width(width);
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
