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
/// Link rules shared with the web.
pub mod link {
    /// An address that leaves the app, as the web Link decides it: `http:`, `https:` or protocol-relative.
    pub fn is_external(href: &str) -> bool {
        ["http://", "https://", "//"]
            .iter()
            .any(|prefix| href.starts_with(prefix))
    }

    #[cfg(test)]
    mod tests {
        use super::is_external;

        #[test]
        fn external_addresses_are_those_with_a_web_origin() {
            assert!(is_external("https://example.com"));
            assert!(is_external("//cdn.example.com/a"));
            assert!(!is_external("/docs"));
            assert!(!is_external("docs/guide"));
        }
    }
}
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

/// The plain-Rust rules of the `LayerStack` global (header.slint): the stacked headers and banners of one window, their
/// slots, the pruning of layers that stop reporting, and the hide-on-scroll threshold. The app's wiring (`wire_ui!`) keeps
/// one table per window and advances its beat every 100 ms while layers exist. No Slint type is named here.
///
/// A layer reports its key, whether it is a banner, its stack index and the height it takes (0 while collapsed). Its slot
/// is the sum of the heights of the layers before it. Order: banners before headers (as on the web), then stack index,
/// then registration. A layer that is not reported for two beats (a removed `if`) is pruned.
pub mod layer_stack {
    /// One layer as the table keeps it.
    #[derive(Debug, Clone)]
    struct Entry {
        key: String,
        banner: bool,
        stack: i32,
        /// Registration order: the sequence number of the first report of the key.
        seq: u64,
        height: f32,
        /// The beat of its last report.
        beat: i32,
    }

    impl Entry {
        /// The sort key: banners (0) before headers (1), then stack index, then registration.
        fn order(&self) -> (u8, i32, u64) {
            (u8::from(!self.banner), self.stack, self.seq)
        }
    }

    /// The layers of one window.
    #[derive(Debug, Default)]
    pub struct LayerTable {
        entries: Vec<Entry>,
        keys: u64,
        seq: u64,
        beat: i32,
    }

    impl LayerTable {
        /// A key no other layer of this window has.
        pub fn fresh_key(&mut self) -> String {
            self.keys += 1;
            format!("layer-{}", self.keys)
        }

        /// Records a layer's type, stack index, height and beat. The first report of a key registers it.
        pub fn report(&mut self, key: &str, banner: bool, stack: i32, height: f32, beat: i32) {
            if let Some(entry) = self.entries.iter_mut().find(|e| e.key == key) {
                entry.banner = banner;
                entry.stack = stack;
                entry.height = height;
                entry.beat = beat;
                return;
            }
            self.seq += 1;
            self.entries.push(Entry {
                key: key.to_owned(),
                banner,
                stack,
                seq: self.seq,
                height,
                beat,
            });
        }

        /// The top of the slot of `key`: the heights of the layers before it. Zero for an unknown key. The empty key asks
        /// for the height of the whole stack, which the web publishes as `--rl-header-height`.
        pub fn top_of(&self, key: &str) -> f32 {
            if key.is_empty() {
                return self.entries.iter().map(|e| e.height.max(0.0)).sum();
            }
            let Some(me) = self.entries.iter().find(|e| e.key == key) else {
                return 0.0;
            };
            let mine = me.order();
            self.entries
                .iter()
                .filter(|e| e.order() < mine)
                .map(|e| e.height.max(0.0))
                .sum()
        }

        /// Advances the beat and prunes the layers that have not reported for two beats. Returns the new beat, which the
        /// caller writes to the `LayerStack.beat` property; the layers then report again.
        pub fn tick(&mut self) -> i32 {
            self.beat += 1;
            let beat = self.beat;
            self.entries.retain(|e| beat - e.beat < 2);
            beat
        }

        /// True when no layer is registered: the timer can stop.
        pub fn is_empty(&self) -> bool {
            self.entries.is_empty()
        }

        /// The number of registered layers.
        pub fn len(&self) -> usize {
            self.entries.len()
        }
    }

    /// Whether a hide-on-scroll layer is collapsed, for the shared scroll state (`LayerStack.scroll-y`, the distance scrolled
    /// from the top, and `scroll-down`). Collapsed once the page is past 50 px and is either moving down or past 100 px.
    /// A layer outside the scrolled column reads the same state, so every layer collapses together, as on the web.
    pub fn hidden(scroll_y: f32, scroll_down: bool) -> bool {
        scroll_y > 50.0 && (scroll_down || scroll_y > 100.0)
    }

    #[cfg(test)]
    mod tests {
        use super::{LayerTable, hidden};

        #[test]
        fn banners_sit_above_headers_then_by_stack_index_then_registration() {
            let mut table = LayerTable::default();
            let header = table.fresh_key();
            let banner = table.fresh_key();
            let early = table.fresh_key();
            table.report(&header, false, 0, 64.0, 0);
            table.report(&banner, true, 0, 40.0, 0);
            table.report(&early, false, -1, 10.0, 0);

            assert_eq!(table.top_of(&banner), 0.0, "a banner is above every header");
            assert_eq!(
                table.top_of(&early),
                40.0,
                "then the header with the lower stack index"
            );
            assert_eq!(
                table.top_of(&header),
                50.0,
                "then the header with the higher stack index"
            );
            assert_eq!(table.top_of("unknown"), 0.0);
        }

        #[test]
        fn a_mid_page_banner_is_placed_by_the_same_rule() {
            // The web rule: a banner sorts before any header. A banner declared deep in a page takes the top slot, and the
            // header moves down below it.
            let mut table = LayerTable::default();
            let header = table.fresh_key();
            let mid_page = table.fresh_key();
            table.report(&header, false, 0, 64.0, 0);
            table.report(&mid_page, true, 0, 48.0, 0);
            assert_eq!(table.top_of(&mid_page), 0.0);
            assert_eq!(table.top_of(&header), 48.0);

            // A collapsed banner reports 0, so the header moves to the top.
            table.report(&mid_page, true, 0, 0.0, 0);
            assert_eq!(table.top_of(&header), 0.0);
        }

        #[test]
        fn a_layer_not_reported_for_two_beats_is_pruned() {
            let mut table = LayerTable::default();
            let gone = table.fresh_key();
            let live = table.fresh_key();

            let beat = table.tick();
            table.report(&gone, false, 0, 40.0, beat);
            table.report(&live, false, 1, 64.0, beat);

            let beat = table.tick();
            table.report(&live, false, 1, 64.0, beat);
            assert_eq!(table.len(), 2, "one missed beat is kept");

            let beat = table.tick();
            table.report(&live, false, 1, 64.0, beat);
            assert_eq!(table.len(), 1, "two missed beats are pruned");
            assert_eq!(table.top_of(&live), 0.0);

            let beat = table.tick();
            table.report(&live, false, 1, 64.0, beat);
            assert!(!table.is_empty());
            // Without reports the last layer goes too, and the timer can stop.
            table.tick();
            table.tick();
            assert!(table.is_empty());
        }

        #[test]
        fn hide_on_scroll_uses_the_web_thresholds() {
            // Not past 50 px: never hidden.
            assert!(!hidden(50.0, true));
            // Past 50 px and moving down: hidden.
            assert!(hidden(60.0, true));
            // Past 50 px, moving up, not past 100 px: shown.
            assert!(!hidden(60.0, false));
            // Past 100 px: hidden even when moving up.
            assert!(hidden(120.0, false));
        }
    }
}
