// Compiles the update window markup (REL.3). One small file on the shared design system. The project file (slint-project.json)
// names ui/update.slint and sets the edition and the experimental features.
use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    // Slint's compiler recurses deeper than the default build-script stack on Windows for the shared components.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(compile_slint)
        .unwrap()
        .join()
        .unwrap();
}

fn compile_slint() {
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=ui/update.slint");
    let libraries = HashMap::from([
        (
            "rimelight_design".to_string(),
            PathBuf::from(rimelight_design::UI_DIR),
        ),
        (
            "rimelight_ui".to_string(),
            PathBuf::from(rimelight_ui::UI_DIR),
        ),
        (
            "rimelight_shell".to_string(),
            PathBuf::from(rimelight_shell::UI_DIR),
        ),
    ]);
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_library_paths(libraries);
    slint_build::compile_with_config("slint-project.json", config)
        .expect("slint: ui/update.slint failed to compile");
}
