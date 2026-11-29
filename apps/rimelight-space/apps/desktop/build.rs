// Embeds the app icon and version information in space_desktop.exe on Windows.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    rimelight_build::embed_windows_app_resources(
        "Rimelight Space",
        "space_desktop",
        "space_desktop.exe",
        "../../assets/logo/logo_color.ico",
    );
}
