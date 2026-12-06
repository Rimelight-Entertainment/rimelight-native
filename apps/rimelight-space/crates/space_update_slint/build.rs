// Compiles the update window markup (REL.3). One small file, so this crate builds in a moment.
fn main() {
    slint_build::compile_with_config(
        "ui/update.slint",
        slint_build::CompilerConfiguration::new().with_edition((1, 19)),
    )
    .expect("slint: ui/update.slint failed to compile");
}
