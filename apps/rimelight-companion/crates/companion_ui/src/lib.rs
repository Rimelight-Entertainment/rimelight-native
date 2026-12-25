//! The window of Rimelight Companion: the frame that the Rimelight apps share (`shell`), its pages over the game's content
//! (`pages`), the player's decks and guides (`decks`, `guides`), the account and what players share (`online`), and the keyboard shortcuts (`keymap`). What the pages show is read by `companion_core`.

mod decks;
mod guides;
mod keymap;
pub mod online;
mod pages;
pub mod shell;
mod theme;

use companion_ui_slint as generated;
