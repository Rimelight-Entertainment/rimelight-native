//! The window over the game that Slint makes of `crates/companion_ui/ui/lookup.slint`. It is apart from the app's own window
//! (`companion_ui_slint`), so the two are never built at once: one of them alone takes most of the memory there is.

// Slint's generated code contains unsafe vtable statics. Only this module may allow it.
#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;
