// Compiles the set-up window (ui/setup.slint) on Windows. The start-up update window is the shared crate rimelight_update_slint,
// and the app shell and every page are compiled by crates/rimelight_personal_ui_slint.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=ui/setup.slint");
    println!("cargo::rerun-if-changed=ui/app.slint");
    // The window is compiled from ui/app.slint. The project file names that entry and sets the edition and the
    // experimental features.
    slint_build::compile_with_config(
        "slint-project.json",
        slint_build::CompilerConfiguration::new(),
    )
    .expect("slint: ui/app.slint failed to compile");
    rimelight_build::embed_windows_app_resources(
        "Rimelight Personal",
        "personal_desktop",
        "personal_desktop.exe",
        "../../assets/logo/logo_color.ico",
    );
}
