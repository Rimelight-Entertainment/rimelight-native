//! The window of Rimelight Companion: the frame that the Rimelight apps share (`shell`), its pages over the game's content
//! (`pages`), the player's decks and guides (`decks`, `guides`), the account what players share (`online`), the small windows over the game (`overlay`), the passive tree (`tree`), and the keyboard shortcuts (`keymap`). What the pages show is read by `companion_core`.

mod decks;
mod guides;
mod hero_builds;
mod keymap;
pub mod online;
mod overlay;
mod pages;
pub mod shell;
mod theme;
mod tree;
pub mod updates;

use companion_ui_slint as generated;
