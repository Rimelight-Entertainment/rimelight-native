// Compiles the start-up update window (ui/update.slint) on Windows, the only Slint markup this app ships. The app shell and
// every page are compiled by crates/rimelight_personal_ui_slint.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=ui/update.slint");
    println!("cargo::rerun-if-changed=ui/setup.slint");
    println!("cargo::rerun-if-changed=ui/app.slint");
    println!("cargo::rerun-if-changed=../../assets/logo/logo_color.ico");
    // Both windows are compiled from ui/app.slint, so one generated module holds them.
    slint_build::compile("ui/app.slint").expect("slint: ui/app.slint failed to compile");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // The app icon and version information inside personal_desktop.exe. The version is taken from the
        // package version, as rimelight-media does.
        let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());
        let mut parts: Vec<String> = version
            .split(['.', '-'])
            .take(3)
            .map(str::to_string)
            .collect();
        parts.resize(3, "0".into());
        let commas = format!("{},{},{},0", parts[0], parts[1], parts[2]);
        let manifest = std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_default()
            .replace('\\', "/");
        let rc = format!(
            r#"1 ICON "{manifest}/../../assets/logo/logo_color.ico"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Rimelight Entertainment"
            VALUE "FileDescription", "Rimelight Personal"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "personal_desktop"
            VALUE "OriginalFilename", "personal_desktop.exe"
            VALUE "ProductName", "Rimelight Personal"
            VALUE "ProductVersion", "{version}"
            VALUE "LegalCopyright", "Rimelight Entertainment"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x409, 1200
    END
END
"#
        );
        let out =
            std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("app.rc");
        std::fs::write(&out, rc).expect("write app.rc");
        embed_resource::compile(&out, embed_resource::NONE)
            .manifest_optional()
            .expect("the resources compile");
    }
}
