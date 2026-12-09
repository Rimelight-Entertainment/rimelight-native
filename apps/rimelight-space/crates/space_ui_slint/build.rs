use std::collections::HashMap;
use std::path::PathBuf;

// Compiles the Slint markup that lives in space_ui (decision 0013). The markup stays in `crates/space_ui/ui/`,
// so the UI tests and asset checks keep their paths.
// slint-build reports every file main.slint imports to cargo, so a gallery-only file (the stories in ui/stories/, which
// the shared gallery in rimelight-rs loads) does not rebuild this crate.
fn main() {
    // Slint 1.19's compiler recurses deeper than the default build-script stack on Windows for this UI.
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(build)
        .unwrap()
        .join()
        .unwrap();
}

fn build() {
    println!("cargo::rerun-if-changed=slint-project.json");
    // `@rimelight_design/tokens.slint` is the shared design tokens (packages/design in the web monorepo).
    // `@rimelight_ui/...` is the shared component library (rimelight-rs, ST2.3); `@rimelight_shell/...` the shared shell (ST2.5a).
    // Debug builds keep element debug info: the UI tests find elements by accessible label (ElementHandle).
    // The project file (slint-project.json) names ../space_ui/ui/main.slint and sets the edition and the experimental features.
    let debug_info = std::env::var("PROFILE").is_ok_and(|profile| profile == "debug");
    let config = slint_build::CompilerConfiguration::new()
        .with_debug_info(debug_info)
        .with_library_paths(HashMap::from([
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
            (
                "space_area_company".to_string(),
                PathBuf::from(space_area_company::UI_DIR),
            ),
            (
                "space_area_management".to_string(),
                PathBuf::from(space_area_management::UI_DIR),
            ),
            (
                "space_area_admin".to_string(),
                PathBuf::from(space_area_admin::UI_DIR),
            ),
            (
                "space_area_projects".to_string(),
                PathBuf::from(space_area_projects::UI_DIR),
            ),
            (
                "space_area_home".to_string(),
                PathBuf::from(space_area_home::UI_DIR),
            ),
            (
                "space_area_content".to_string(),
                PathBuf::from(space_area_content::UI_DIR),
            ),
            (
                "rimelight_editor".to_string(),
                PathBuf::from(rimelight_editor::UI_DIR),
            ),
            (
                "canvas_ui".to_string(),
                // By path, not through the crate: the canvas crate links FFmpeg, whose DLLs a build script cannot load.
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/canvas_ui/ui"),
            ),
            // The shared Mail page (packages/mail_ui): `@mail_ui/mail.slint`. Every Space app compiles this crate, so the
            // desktop, web, Android and gallery builds all get it from here.
            ("mail_ui".to_string(), PathBuf::from(mail_ui::UI_DIR)),
            // The shared drive page (packages/drive_ui): `@drive_ui/drive.slint`. By path, like canvas_ui: drive_ui links
            // rimelight_media (FFmpeg on Windows), and a build script cannot load those DLLs.
            (
                "drive_ui".to_string(),
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/drive_ui/ui"),
            ),
            // The shared audit log (packages/audit_ui): `@audit_ui/audit.slint`. By path, like drive_ui.
            (
                "audit_ui".to_string(),
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/audit_ui/ui"),
            ),
            // The shared Tasks page (packages/tasks_ui): `@tasks_ui/todos.slint`.
            ("tasks_ui".to_string(), PathBuf::from(tasks_ui::UI_DIR)),
            // The shared Notes and Notebooks pages (packages/notebook_ui): `@notebook_ui/notes.slint` and `notebooks.slint`.
            (
                "notebook_ui".to_string(),
                PathBuf::from(notebook_ui::UI_DIR),
            ),
            (
                "rimelight_personal_feature_focus".to_string(),
                PathBuf::from(rimelight_personal_feature_focus::UI_DIR),
            ),
        ]));
    slint_build::compile_with_config("slint-project.json", config)
        .expect("slint: ui/main.slint failed to compile");
}
