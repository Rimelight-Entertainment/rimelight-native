//! WS7 "keeping it standard": the component specs (`packages/design/spec/components/*.json` in the web monorepo, checked
//! out by cargo as the `rimelight_design` dependency) and this repo must agree.
//!
//! - Every spec whose `platforms.slint` is `done` and that is not `excluded` has a Slint file here, and a gallery story.
//! - Every gallery story (outside Foundations) belongs to a spec marked done on Slint.
//!
//! Matching rules: a spec's Slint file is `<kebab name>.slint` or `<kebab alias>.slint`, found anywhere under `packages/ui`
//! (`ColorPicker` -> `color-picker.slint`). A story id is `section/tail`. A spec matches a story when the tail equals the
//! kebab-case of the spec name or of one of its aliases. A story that shows several components is listed in [`COVERED_BY`].
//! Both tests list every offender at once.

use rimelight_gallery::registry::{STORIES, Section};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Done on Slint but shown by another component's story: (component name, story id).
const COVERED_BY: &[(&str, &str)] = &[
    ("Rail", "shell/rail-sidebar"),
    ("Sidebar", "shell/rail-sidebar"),
    ("TabBar", "shell/tabs-split"),
    ("SplitPane", "shell/tabs-split"),
    ("TabStrip", "components/tabs"),
    ("Button", "components/spike-button-card"),
    ("Card", "components/spike-button-card"),
    ("Dialog", "components/spike-overlays"),
    ("Menu", "components/spike-overlays"),
];

#[derive(Debug)]
struct Entry {
    name: String,
    aliases: Vec<String>,
    slint_done: bool,
    excluded: bool,
}

fn kebab(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c.is_ascii_uppercase() {
            if prev_lower {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        }
    }
    out
}

/// Reads every spec file in `<monorepo>/packages/design/spec/components`, sorted by file name.
fn specs() -> Vec<Entry> {
    // UI_DIR is `<monorepo>/packages/design/crate/ui`; the spec directory sits two levels up.
    let dir = Path::new(rimelight_design::UI_DIR).join("../../spec/components");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|f| f.expect("read spec directory entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let entries: Vec<Entry> = files
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            let spec: serde_json::Value = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
            let name = spec["name"]
                .as_str()
                .unwrap_or_else(|| panic!("{}: no string `name`", path.display()))
                .to_string();
            let aliases = spec["aliases"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|a| a.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Entry {
                name,
                aliases,
                slint_done: spec["platforms"]["slint"] == "done",
                excluded: !spec["excluded"].is_null(),
            }
        })
        .collect();
    assert!(
        entries.len() > 100,
        "parsed only {} component specs from {}",
        entries.len(),
        dir.display()
    );
    entries
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `.slint` file under `dir`, recursively.
fn slint_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut children: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|c| c.expect("read directory entry").path())
        .collect();
    children.sort();
    for path in children {
        if path.is_dir() {
            slint_files(&path, out);
        } else if path.extension().is_some_and(|x| x == "slint") {
            out.push(path);
        }
    }
}

/// The file names a spec's Slint file may have: the kebab name first, then each kebab alias.
fn slint_names(e: &Entry) -> Vec<String> {
    std::iter::once(&e.name)
        .chain(&e.aliases)
        .map(|n| format!("{}.slint", kebab(n)))
        .collect()
}

/// The first Slint file, in [`slint_names`] order, that exists under `packages/ui`.
fn find_slint(files: &[PathBuf], e: &Entry) -> Option<PathBuf> {
    slint_names(e).into_iter().find_map(|wanted| {
        files
            .iter()
            .find(|f| f.file_name().is_some_and(|n| n == wanted.as_str()))
            .cloned()
    })
}

fn keys(e: &Entry) -> BTreeSet<String> {
    std::iter::once(&e.name)
        .chain(&e.aliases)
        .map(|n| kebab(n))
        .collect()
}

fn tail(id: &str) -> &str {
    id.split_once('/').map_or(id, |(_, t)| t)
}

fn has_story(e: &Entry) -> bool {
    let keys = keys(e);
    STORIES.iter().any(|s| keys.contains(tail(s.id)))
        || COVERED_BY
            .iter()
            .any(|(c, id)| *c == e.name && STORIES.iter().any(|s| s.id == *id))
}

#[test]
fn done_on_slint_has_a_file_and_a_story() {
    let root = repo_root();
    let mut files = Vec::new();
    slint_files(&root.join("packages/ui"), &mut files);
    let mut problems = Vec::new();
    for e in specs().iter().filter(|e| e.slint_done && !e.excluded) {
        if find_slint(&files, e).is_none() {
            problems.push(format!(
                "{}: no Slint file under packages/ui named {}",
                e.name,
                slint_names(e).join(" or ")
            ));
        }
        if !has_story(e) {
            problems.push(format!("{}: no gallery story", e.name));
        }
    }
    assert!(
        problems.is_empty(),
        "{} spec problem(s), fix the spec or the component:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// Report mode (parity plan, phase 3 step 2): a story whose component has no spec yet is listed, not failed.
/// Each tier's migration (phase 5) removes its entries; the test switches to failing when the list is empty.
#[test]
fn every_story_has_a_spec() {
    let all = specs();
    let mut unmapped = Vec::new();
    for s in STORIES.iter().filter(|s| s.section != Section::Foundations) {
        let known = all.iter().any(|e| keys(e).contains(tail(s.id)))
            || COVERED_BY
                .iter()
                .any(|(c, id)| *id == s.id && all.iter().any(|e| e.name == *c));
        if !known {
            unmapped.push(s.id);
        }
    }
    if !unmapped.is_empty() {
        eprintln!(
            "{} stories have no spec yet (report mode):\n{}",
            unmapped.len(),
            unmapped.join("\n")
        );
    }
}
