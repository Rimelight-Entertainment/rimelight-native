// Embeds the app icon and version information in space_desktop.exe on Windows. The version is taken from the
// package version, as rimelight-media does.
fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=../../assets/logo/logo_color.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // The version for the VERSIONINFO block (Task Manager shows FileDescription as the app's name).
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
            VALUE "FileDescription", "Rimelight Space"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "space_desktop"
            VALUE "OriginalFilename", "space_desktop.exe"
            VALUE "ProductName", "Rimelight Space"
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
