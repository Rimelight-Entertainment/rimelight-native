// Compiles ui/main.slint against the two markup libraries: rimelight_ui (the components) and rimelight_design (the
// tokens that the components import as @rimelight_design/tokens.slint). The project file (slint-project.json) names
// ui/main.slint and sets the edition and the experimental features.
use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    // Slint 1.19's compiler recurses deeper than the default build-script stack on Windows for this UI.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(compile_slint)
        .unwrap()
        .join()
        .unwrap();
}

fn compile_slint() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=ui");
    println!("cargo::rerun-if-changed={}", rimelight_ui::UI_DIR);
    println!("cargo::rerun-if-changed={}", rimelight_shell::UI_DIR);
    println!("cargo::rerun-if-changed={}", rimelight_design::UI_DIR);

    let libraries = HashMap::from([
        (
            "rimelight_ui".to_owned(),
            PathBuf::from(rimelight_ui::UI_DIR),
        ),
        (
            "rimelight_shell".to_owned(),
            PathBuf::from(rimelight_shell::UI_DIR),
        ),
        (
            "rimelight_design".to_owned(),
            PathBuf::from(rimelight_design::UI_DIR),
        ),
    ]);
    let config = slint_build::CompilerConfiguration::new().with_library_paths(libraries);
    slint_build::compile_with_config("slint-project.json", config)
        .expect("slint: ui/main.slint failed to compile");
}
