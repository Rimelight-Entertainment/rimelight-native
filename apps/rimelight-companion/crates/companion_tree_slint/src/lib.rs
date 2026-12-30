//! The window of the passive tree that Slint makes of `crates/companion_ui/ui/tree.slint`. It is apart from the app's own window
//! (`companion_ui_slint`), which has no memory to spare for more markup.

// Slint's generated code contains unsafe vtable statics. Only this module may allow it.
#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;
