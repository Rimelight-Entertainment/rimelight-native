//! Wires the `Ui` and `Router` globals of `rimelight_ui/ui/ui.slint` to the plain resolver in [`crate::ui`]. The app
//! expands [`wire_ui!`] in its own crate, where the generated `Ui`, `UiState`, `UiEnv`, `BoxStyle`, `TextStyle` and
//! `Router` types are in scope. This module names no generated type.
//!
//! The builtin enums of the markup (`LayoutAlignment`, `TextWrap`, `TextOverflow`, `TextHorizontalAlignment`) are not
//! public in `slint::language` (their `enum` declarations are private in `i_slint_common`), so the expansion names them
//! through `slint::private_unstable_api::re_exports`, the same path the Slint code generator uses for them.

/// Emits `install_ui`, which sets the `Ui.box`, `Ui.text` and `Router.navigate` callbacks of one window.
///
/// Arguments, in order: the generated `Ui` global, `UiState`, `UiEnv`, `BoxStyle`, `TextStyle` and `Router` global.
///
/// The expansion adds:
///
/// - `install_ui<'a, C>(component: &'a C, navigate: impl Fn(&str) + 'static)`: `C` is the window type. It sets
///   `Ui.box` and `Ui.text` to the resolver ([`crate::ui::resolve_box`] and [`crate::ui::resolve_text`]) and
///   `Router.navigate` to `navigate`. Call it once per window, after the window is created.
///
/// ```ignore
/// slint::include_modules!();
///
/// rimelight_ui_kit::wire_ui!(Ui, UiState, UiEnv, BoxStyle, TextStyle, Router);
///
/// fn main() -> Result<(), slint::PlatformError> {
///     let window = MainWindow::new()?;
///     install_ui(&window, |href| println!("navigate: {href}"));
///     window.run()
/// }
/// ```
#[macro_export]
macro_rules! wire_ui {
    ($ui:path, $state:path, $env:path, $box_style:path, $text_style:path, $router:path $(,)?) => {
        /// Sets `Ui.box`, `Ui.text` (the resolver) and `Router.navigate` (`navigate`) on the window `component`.
        pub fn install_ui<'a, C>(component: &'a C, navigate: impl Fn(&str) + 'static)
        where
            $ui: ::slint::Global<'a, C>,
            $router: ::slint::Global<'a, C>,
        {
            let ui = <$ui as ::slint::Global<'a, C>>::get(component);
            ui.on_box(
                |component: ::slint::SharedString,
                 slot: ::slint::SharedString,
                 variants: ::slint::SharedString,
                 extra: ::slint::SharedString,
                 state: $state,
                 env: $env| {
                    let style = $crate::ui::resolve_box(
                        component.as_str(),
                        slot.as_str(),
                        variants.as_str(),
                        extra.as_str(),
                        &__ui_wire_state(&state),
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
                 env: $env| {
                    let style = $crate::ui::resolve_text(
                        component.as_str(),
                        slot.as_str(),
                        variants.as_str(),
                        extra.as_str(),
                        &__ui_wire_state(&state),
                        &__ui_wire_env(&env),
                    );
                    __ui_wire_text(style)
                },
            );
            let router = <$router as ::slint::Global<'a, C>>::get(component);
            router.on_navigate(move |href: ::slint::SharedString| navigate(href.as_str()));
        }

        fn __ui_wire_state(state: &$state) -> $crate::ui::State {
            $crate::ui::State {
                hovered: state.hovered,
                pressed: state.pressed,
                focus_visible: state.focus_visible,
                disabled: state.disabled,
                selected: state.selected,
                open: state.open,
                checked: state.checked,
                invalid: state.invalid,
                first: state.first,
                last: state.last,
            }
        }

        fn __ui_wire_env(env: &$env) -> $crate::ui::Env {
            $crate::ui::Env {
                dark: env.dark,
                zoom: env.zoom,
                text_scale: env.text_scale,
                viewport_width: env.viewport_width,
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
                radius_top_left: s.radius_top_left,
                radius_top_right: s.radius_top_right,
                radius_bottom_left: s.radius_bottom_left,
                radius_bottom_right: s.radius_bottom_right,
                padding_left: s.padding_left,
                padding_top: s.padding_top,
                padding_right: s.padding_right,
                padding_bottom: s.padding_bottom,
                spacing: s.spacing,
                fill_width: s.fill_width,
                fill_height: s.fill_height,
                width: s.width,
                height: s.height,
                min_width: s.min_width,
                min_height: s.min_height,
                max_width: s.max_width,
                max_height: s.max_height,
                outline_color: s.outline_color,
                outline_width: s.outline_width,
                outline_offset: s.outline_offset,
                shadow_color: s.shadow_color,
                shadow_blur: s.shadow_blur,
                shadow_offset_y: s.shadow_offset_y,
                opacity: s.opacity,
                visible: s.visible,
                alignment: __ui_wire_align(s.alignment),
                cross_alignment: __ui_wire_align(s.cross_alignment),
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
                uppercase: s.uppercase,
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
