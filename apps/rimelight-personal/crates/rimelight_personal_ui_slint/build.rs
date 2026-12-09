// Compiles ui/app.slint, the app shell. Library paths let the markup import by name:
// - `rimelight_design`: the design tokens (`@rimelight_design/tokens.slint`).
// - `rimelight_ui`: the component library (`@rimelight_ui/components/...`).
// - `rimelight_shell`: the shared shell components (`@rimelight_shell/components/...`).
// - `rimelight_personal_feature_<page>`: one per feature crate (`@rimelight_personal_feature_<page>/<page>.slint`). Keep this list in step
//   with the feature crates in Cargo.toml. A new page adds its line here.
// Only this crate compiles Slint for the app; feature crates ship markup and plain Rust (crates/features/README.md).
use std::collections::HashMap;
use std::path::PathBuf;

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
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=slint-project.json");
    println!("cargo::rerun-if-changed=ui");

    let mut libraries: HashMap<String, PathBuf> = HashMap::from([
        (
            "rimelight_design".to_owned(),
            PathBuf::from(rimelight_design::UI_DIR),
        ),
        (
            "rimelight_ui".to_owned(),
            PathBuf::from(rimelight_ui::UI_DIR),
        ),
        (
            "rimelight_shell".to_owned(),
            PathBuf::from(rimelight_shell::UI_DIR),
        ),
        // The shared Mail page and its dialogs (packages/mail_ui), imported as `@mail_ui/mail.slint`.
        ("mail_ui".to_owned(), PathBuf::from(mail_ui::UI_DIR)),
        // The shared asset browser (packages/drive_ui), imported as `@drive_ui/drive.slint`. The Assets page composes its parts.
        ("drive_ui".to_owned(), PathBuf::from(drive_ui::UI_DIR)),
        // The shared audit log (packages/audit_ui), imported as `@audit_ui/audit.slint`. The Admin page composes its parts.
        ("audit_ui".to_owned(), PathBuf::from(audit_ui::UI_DIR)),
        // The shared Notes and Notebooks pages (packages/notebook_ui), imported as `@notebook_ui/notes.slint` and `notebooks.slint`.
        ("notebook_ui".to_owned(), PathBuf::from(notebook_ui::UI_DIR)),
        // The shared Tasks page (packages/tasks_ui), imported as `@tasks_ui/todos.slint`.
        ("tasks_ui".to_owned(), PathBuf::from(tasks_ui::UI_DIR)),
        // The shared Canvas (packages/canvas_ui), imported as `@canvas_ui/canvas.slint`, `canvas-list.slint` and so on. The path is
        // by directory, not through the crate: the canvas crate links FFmpeg, whose DLLs a build script cannot load (as Space does).
        (
            "canvas_ui".to_owned(),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../../packages/canvas_ui/ui"),
        ),
    ]);
    let features: [(&str, &str); 10] = [
        ("overview", rimelight_personal_feature_overview::UI_DIR),
        ("focus", rimelight_personal_feature_focus::UI_DIR),
        ("habits", rimelight_personal_feature_habits::UI_DIR),
        ("music", rimelight_personal_feature_music::UI_DIR),
        ("watchlist", rimelight_personal_feature_watchlist::UI_DIR),
        ("projects", rimelight_personal_feature_projects::UI_DIR),
        ("finances", rimelight_personal_feature_finances::UI_DIR),
        ("housing", rimelight_personal_feature_housing::UI_DIR),
        ("health", rimelight_personal_feature_health::UI_DIR),
        ("storage", rimelight_personal_feature_storage::UI_DIR),
    ];
    for (page, dir) in features {
        println!("cargo::rerun-if-changed={dir}");
        libraries.insert(
            format!("rimelight_personal_feature_{page}"),
            PathBuf::from(dir),
        );
    }

    // Debug info lets the headless tests find elements by accessible label (i-slint-backend-testing).
    // The translations (translations/<lang>/LC_MESSAGES/<crate>.po) are compiled in; `select_bundled_translation` picks one at run
    // time (src/shell.rs, `apply_language`).
    // The project file (slint-project.json) names ui/app.slint as the entry and sets the edition and the experimental features.
    let config = slint_build::CompilerConfiguration::new()
        .with_library_paths(libraries)
        .with_bundled_translations("translations")
        .with_debug_info(true);
    slint_build::compile_with_config("slint-project.json", config)
        .expect("slint: ui/app.slint failed to compile");
}
