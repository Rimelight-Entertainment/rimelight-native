// Compiles the test markup files in `../space_ui/tests/ui/markup/` together, as one Slint build, so the windows share one
// copy of the component library. Imports such as "@rimelight_ui/components/banner.slint" resolve through the library
// paths below, and plain "ui/..." imports resolve against the space_ui crate root.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{env, fs, thread};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let ui_crate = manifest
        .join("../space_ui")
        .canonicalize()
        .expect("space_ui crate dir");
    let markup = ui_crate.join("tests/ui/markup");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    println!("cargo::rerun-if-changed={}", markup.display());

    let mut files: Vec<PathBuf> = fs::read_dir(&markup)
        .expect("read tests/ui/markup")
        .filter_map(|e| {
            let path = e.ok()?.path();
            (path.extension()? == "slint").then_some(path)
        })
        .collect();
    files.sort();

    // Slint's compiler recurses deeper than the default thread stack for the larger markup files.
    let entry = entry_file(&files, &out);
    let deps = thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || compile(&entry, &out.join("windows.rs"), &ui_crate))
        .expect("spawn the slint compile thread")
        .join()
        .expect("slint compile thread");
    for dep in deps {
        println!("cargo::rerun-if-changed={}", dep.display());
    }
}

/// The names a markup file exports: its own components, globals, structs and enums, and the ones it re-exports.
fn exported(markup: &str) -> Vec<String> {
    let code: String = markup
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    let mut names = Vec::new();
    for item in code.split("export ").skip(1) {
        if let Some(list) = item.trim_start().strip_prefix('{') {
            let list = list.split('}').next().unwrap_or("");
            names.extend(list.split(',').map(|name| name.trim().to_owned()));
        } else if let Some(name) = item.split_whitespace().nth(1) {
            names.push(name.to_owned());
        }
    }
    names.retain(|name| !name.is_empty());
    names
}

/// Writes the one markup file that exports every test window, and returns its path. The windows share one copy of the
/// component library this way; a copy for each file took more than 6 GB to compile. Two files can't export their own
/// component under the same name.
fn entry_file(files: &[PathBuf], out: &Path) -> PathBuf {
    let mut seen = HashSet::new();
    let mut entry = String::new();
    for file in files {
        let markup = fs::read_to_string(file).expect("read a test markup file");
        let mut names = exported(&markup);
        for name in &names {
            let own = markup.contains(&format!("export component {name} "));
            assert!(!own || !seen.contains(name), "two test files export {name}");
        }
        names.retain(|name| seen.insert(name.clone()));
        if !names.is_empty() {
            let (names, file) = (names.join(", "), json_string(file).replace("\\\\", "/"));
            entry += &format!("export {{ {names} }} from {file};\n");
        }
    }
    let path = out.join("windows.slint");
    fs::write(&path, entry).expect("write windows.slint in OUT_DIR");
    path
}

fn compile(input: &Path, output: &Path, ui_crate: &Path) -> Vec<PathBuf> {
    // `@rimelight_design/tokens.slint` is the shared design tokens (packages/design in the web monorepo).
    // `@rimelight_ui/...` is the shared component library (rimelight-rs, ST2.3); `@rimelight_shell/...` the shared shell (ST2.5a).
    let config = slint_build::CompilerConfiguration::new()
        .with_include_paths(vec![ui_crate.to_path_buf()])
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
                // By path, not through the crate: it links FFmpeg, whose DLLs a build script cannot load.
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../areas/company/ui"),
            ),
        ]));
    let project = project_file(input, output);
    slint_build::compile_with_output_path(&project, output, config)
        .unwrap_or_else(|e| panic!("slint: {} failed to compile: {e}", input.display()))
}

/// Writes the project file into OUT_DIR and returns its path. It sets the edition and the experimental features (named-slots, interfaces).
fn project_file(input: &Path, output: &Path) -> PathBuf {
    let dir = output.with_extension("project");
    fs::create_dir_all(&dir).expect("create the project folder in OUT_DIR");
    let path = dir.join("slint-project.json");
    let json = format!(
        "{{\n  \"edition\": \"1.19\",\n  \"main\": {},\n  \"experimental-features\": [\"named-slots\", \"interfaces\"]\n}}\n",
        json_string(input)
    );
    fs::write(&path, json).expect("write the project file in OUT_DIR");
    path
}

/// A path as a JSON string. A canonical Windows path starts with the verbatim prefix `\\?\`, which is dropped.
fn json_string(path: &Path) -> String {
    let path = path.to_str().expect("a markup path is UTF-8");
    let text = path.strip_prefix(r"\\?\").unwrap_or(path);
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}
