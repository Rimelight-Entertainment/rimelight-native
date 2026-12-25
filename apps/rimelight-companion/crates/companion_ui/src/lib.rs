//! The window of Rimelight Companion: the frame that the Rimelight apps share (`shell`), its pages over the game's content
//! (`pages`), the player's decks (`decks`), and the keyboard shortcuts (`keymap`). What the pages show is read by `companion_core`.

mod decks;
mod keymap;
mod pages;
pub mod shell;
mod theme;

// Slint's generated code contains unsafe vtable statics. Only this module may allow it (the crate denies unsafe).
#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}
