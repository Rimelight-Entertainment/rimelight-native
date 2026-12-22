//! Shared Slint glue for Rimelight's native apps: plain-Rust rules (toast queue, color parsing, table sorting and
//! selection, tree rows, display helpers, select and menu rules, theme types) and the `macro_rules!` that an app expands
//! in its own crate to wire those rules to the Slint types it generates.
//!
//! The layering rule (AGENTS.md, layering 2) applies here: nothing in this crate names a type generated from markup.
//! The Slint side is written as macros the app expands:
//!
//! - [`wire_select!`] and [`wire_menu!`] emit the conversions and the `SelectNav` and `MenuNav` callbacks.
//! - [`wire_color_hex!`] emits the `ColorHex` callback.
//! - [`wire_theme!`] emits the theme setters for the `Tokens` global.
//! - [`wire_page_state!`] emits `load_state`, which maps a [`page_state::PageState`] to the `PageLoadState` enum.
//! - [`toast`] needs no macro: the app's window code calls the queue and sets its own model with
//!   [`toast::sync_model`].
//!
//! The page templates (ST5.4) keep their state here: [`page_state`] (loading, empty, error, ready), [`list`] (the filter,
//! sort and selection of a list page) and [`board`] (the columns and card moves of a board page). The markup for the
//! templates lives in `rimelight_shell` (`ui/templates/`), since it composes `rimelight_ui` components.
//!
//! The utility-language resolver is [`ui`]: `Ui.box` and `Ui.text` resolve a theme slot plus the `ui` and `class` strings
//! to the lengths and colours the window draws, from the shared token values.
//!
//! This crate depends on `slint` for the model helpers and the `Color` type, and on `rimelight_design` for the colour
//! ramps, roles and length tokens that [`ui`] reads.

pub mod accordion;
/// Desktop playback behind the Audio component. Needs the `audio-playback` feature (it pulls in FFmpeg).
#[cfg(feature = "audio-playback")]
pub mod audio_playback;
pub mod board;
pub mod calendar;
pub mod chart;
pub mod chat;
pub mod checkbox_group;
pub mod clipboard;
pub mod color;
pub mod date_format;
pub mod date_input;
pub mod display;
pub mod file_upload;
pub mod form;
pub mod input_menu;
pub mod input_pin;
pub mod input_tags;
pub mod list;
pub mod listbox;
pub mod locale_select;
pub mod menu;
pub mod package_managers;
pub mod page_state;
pub mod radio_nav;
pub mod search;
pub mod select;
pub mod sidebar;
pub mod splitter;
pub mod table;
pub mod theme;
pub mod toast;
pub mod tree;
/// The shared utility-class resolver behind `Ui.box` and `Ui.text`: parsed once per slot, folded per state.
pub mod ui;
mod ui_wire;
pub mod video;
