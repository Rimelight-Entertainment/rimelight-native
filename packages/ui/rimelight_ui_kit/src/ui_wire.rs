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
