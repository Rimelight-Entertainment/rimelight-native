// Headless test: the testing backend, no window on screen. Creating CheckWindow runs the component tree, so a
// component that fails at runtime setup fails here as well as at compile time.

use std::fs;
use std::path::{Path, PathBuf};

use i_slint_backend_testing::init_integration_test_with_mock_time;
use rimelight_ui_check::CheckWindow;

#[test]
fn check_window_instantiates_every_component() {
    init_integration_test_with_mock_time();
    let _window = CheckWindow::new().expect("create CheckWindow");
}

// One scrollbar style across the ecosystem: every app imports ScrollView from the shared scroll-area.slint, never from
// std-widgets.slint (whose ScrollView draws the platform scrollbar). This test fails if any other .slint file does.

// Collects every .slint file under `dir`, skipping build output.
fn collect_slint_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) != Some("target") {
                collect_slint_files(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("slint") {
            out.push(path);
        }
    }
}

// True when the text has `import { ... } from "std-widgets.slint"` naming ScrollView (also as `ScrollView as Name`).
fn imports_std_scroll_view(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find("import") {
        rest = &rest[at + "import".len()..];
        let Some(body) = rest.trim_start().strip_prefix('{') else {
            continue;
        };
        let Some(close) = body.find('}') else {
            continue;
        };
        let names = &body[..close];
        let Some(tail) = body[close + 1..].trim_start().strip_prefix("from") else {
            continue;
        };
        let source = tail.trim_start();
        let from_std = source.starts_with("\"std-widgets.slint\"")
            || source.starts_with("'std-widgets.slint'");
        let names_scroll_view = names
            .split(',')
            .any(|name| name.split(" as ").next().unwrap_or("").trim() == "ScrollView");
        if from_std && names_scroll_view {
            return true;
        }
    }
    false
}

#[test]
fn only_the_shared_scroll_area_imports_std_scroll_view() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let mut files = Vec::new();
    collect_slint_files(&repo.join("apps"), &mut files);
    collect_slint_files(&repo.join("packages"), &mut files);
    assert!(
        !files.is_empty(),
        "no .slint files found under {}",
        repo.display()
    );

    let mut offenders = Vec::new();
    for file in files {
        if file.file_name().and_then(|n| n.to_str()) == Some("scroll-area.slint") {
            continue;
        }
        let text = fs::read_to_string(&file).expect("read a .slint file");
        if imports_std_scroll_view(&text) {
            offenders.push(file.display().to_string());
        }
    }
    assert!(
        offenders.is_empty(),
        "import ScrollView from \"@rimelight_ui/components/scroll-area.slint\", not std-widgets.slint:\n{}",
        offenders.join("\n")
    );
}
