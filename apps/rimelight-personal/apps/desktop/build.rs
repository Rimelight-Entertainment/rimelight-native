// Compiles the start-up update window (ui/update.slint) on Windows, the only Slint markup this app ships. The app shell and
// every page are compiled by crates/rimelight_personal_ui_slint.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=ui/update.slint");
    println!("cargo::rerun-if-changed=ui/setup.slint");
    println!("cargo::rerun-if-changed=ui/app.slint");
    // Both windows are compiled from ui/app.slint, so one generated module holds them. The project file names that entry
    // and sets the edition and the experimental features.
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
