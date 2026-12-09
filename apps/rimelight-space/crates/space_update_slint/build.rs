// Compiles the update window markup (REL.3). One small file, so this crate builds in a moment.
// The project file (slint-project.json) names ui/update.slint and sets the edition and the experimental features.
fn main() {
    println!("cargo::rerun-if-changed=slint-project.json");
    slint_build::compile_with_config(
        "slint-project.json",
        slint_build::CompilerConfiguration::new(),
    )
    .expect("slint: ui/update.slint failed to compile");
}
