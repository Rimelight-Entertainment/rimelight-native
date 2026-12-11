//! The component gallery binary: `cargo run -p rimelight_gallery`. The logic is in the library (`lib.rs`), so an app can
//! run the same gallery with its own stories. On the web the library is the entry point (`web`), so this binary is empty.

#[cfg(not(target_arch = "wasm32"))]
use std::process::ExitCode;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    rimelight_gallery::main_with(None)
}

#[cfg(target_arch = "wasm32")]
fn main() {}
