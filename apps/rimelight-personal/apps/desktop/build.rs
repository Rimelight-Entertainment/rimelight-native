// Compiles the set-up window (ui/setup.slint) on Windows, on the shared design system. The start-up update window is the shared
// crate rimelight_update_slint, and the app shell and every page are compiled by crates/rimelight_personal_ui_slint.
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
    rimelight_build::embed_windows_app_resources(
        "Rimelight Personal",
        "personal_desktop",
        "personal_desktop.exe",
        "../../assets/logo/logo_color.ico",
    );
}

fn compile_slint() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=ui/setup.slint");
    println!("cargo::rerun-if-changed=ui/app.slint");
    // The window is compiled from ui/app.slint. The project file names that entry and sets the edition and the
    // experimental features.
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
        .expect("slint: ui/app.slint failed to compile");
}
