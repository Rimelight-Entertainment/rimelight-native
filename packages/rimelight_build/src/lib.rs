use std::path::PathBuf;

/// Embeds the Windows application icon and `VERSIONINFO` block into the executable.
///
/// `icon_rel_path` is relative to `CARGO_MANIFEST_DIR` (e.g. `../../assets/logo/logo_color.ico`).
pub fn embed_windows_app_resources(
    product_name: &str,
    internal_name: &str,
    exe_name: &str,
    icon_rel_path: &str,
) {
    println!("cargo::rerun-if-changed={icon_rel_path}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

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
        r#"1 ICON "{manifest}/{icon_rel_path}"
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
            VALUE "FileDescription", "{product_name}"
            VALUE "FileVersion", "{version}"
            VALUE "InternalName", "{internal_name}"
            VALUE "OriginalFilename", "{exe_name}"
            VALUE "ProductName", "{product_name}"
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

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("app.rc");
    std::fs::write(&out, rc).expect("write app.rc");
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_optional()
        .expect("the resources compile");
}
