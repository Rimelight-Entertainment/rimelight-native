//! The window that Slint makes of `crates/companion_ui/ui/app.slint`, apart from the code behind it: changing or testing that code
//! doesn't build the window again, which takes most of the time and memory.

// Slint's generated code contains unsafe vtable statics. Only this module may allow it.
#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;
