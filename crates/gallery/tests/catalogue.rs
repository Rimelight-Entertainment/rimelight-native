//! WS7 "keeping it standard": the component specs (`packages/design/spec/components/*.json` in the web monorepo, checked
//! out by cargo as the `rimelight_design` dependency) and this repo must agree.
//!
//! - Every spec whose `platforms.slint` is `true` (done) and that is not `excluded` has a Slint file here, and a gallery story.
//! - Every gallery story (outside Foundations) belongs to a spec marked done on Slint.
//!
//! Matching rules: a spec's Slint file is `<kebab name>.slint` or `<kebab alias>.slint`, found anywhere in the component libraries
//! (`ColorPicker` -> `color-picker.slint`). A story id is `section/tail`. A spec matches a story when the tail equals the
//! kebab-case of the spec name or of one of its aliases. A story that shows several components is listed in [`COVERED_BY`].
//! Both tests list every offender at once.

use rimelight_gallery::harness;
use rimelight_gallery::registry::{STORIES, Section, markup_count};
use serde_json::Value as Json;
use slint_interpreter::{ComponentDefinition, Value, ValueType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Done on Slint but shown by another component's story: (component name, story id).
const COVERED_BY: &[(&str, &str)] = &[
    ("Sidebar", "components/rail"),
    ("SplitPane", "components/tab-bar"),
    ("TabStrip", "components/tabs"),
];

#[derive(Debug)]
struct Entry {
    name: String,
    aliases: Vec<String>,
    slint_done: bool,
    excluded: bool,
    /// The `files.slint` paths of the spec, from the repository root.
    files: Vec<String>,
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

/// Reads every spec file in `<monorepo>/packages/design/spec/components` as JSON, sorted by file name.
fn spec_values() -> Vec<(PathBuf, Json)> {
    // UI_DIR is `<monorepo>/packages/design/crate/ui`; the spec directory sits two levels up.
    let dir = Path::new(rimelight_design::UI_DIR).join("../../spec/components");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|f| f.expect("read spec directory entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let values: Vec<(PathBuf, Json)> = files
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
            let spec: Json = serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
            (path, spec)
        })
        .collect();
    assert!(
        values.len() > 100,
        "parsed only {} component specs from {}",
        values.len(),
        dir.display()
    );
    values
}

fn entry_of(path: &Path, spec: &Json) -> Entry {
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
        slint_done: spec["platforms"]["slint"] == true,
        excluded: !spec["excluded"].is_null(),
        files: spec["files"]["slint"]
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|f| f.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn specs() -> Vec<Entry> {
    spec_values()
        .iter()
        .map(|(path, spec)| entry_of(path, spec))
        .collect()
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The component libraries a spec's Slint file can come from: import name and markup folder, as the crate reports it.
const LIBRARIES: [(&str, &str); 2] = [
    ("rimelight_ui", rimelight_ui::UI_DIR),
    ("rimelight_shell", rimelight_shell::UI_DIR),
];

/// Every `.slint` file of the component libraries.
fn library_files() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for (_, dir) in LIBRARIES {
        slint_files(Path::new(dir), &mut files);
    }
    files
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
            if path.file_name().is_some_and(|n| n == "tests") {
                continue;
            }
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

/// The first file the spec names under `files.slint`, else the first Slint file, in [`slint_names`] order, that exists
/// in the component libraries.
fn find_slint(files: &[PathBuf], e: &Entry) -> Option<PathBuf> {
    e.files
        .iter()
        .find_map(|named| files.iter().find(|f| f.ends_with(named)).cloned())
        .or_else(|| {
            slint_names(e).into_iter().find_map(|wanted| {
                files
                    .iter()
                    .find(|f| f.file_name().is_some_and(|n| n == wanted.as_str()))
                    .cloned()
            })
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
    // An empty placeholder page is not a story: only the stories with markup count.
    let built = &STORIES[..markup_count()];
    built.iter().any(|s| keys.contains(tail(s.id)))
        || COVERED_BY
            .iter()
            .any(|(c, id)| *c == e.name && built.iter().any(|s| s.id == *id))
}

#[test]
fn done_on_slint_has_a_file_and_a_story() {
    let files = library_files();
    let mut problems = Vec::new();
    for e in specs().iter().filter(|e| e.slint_done && !e.excluded) {
        if find_slint(&files, e).is_none() {
            problems.push(format!(
                "{}: no Slint file in the component libraries named {}",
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

// Slint conformance (parity plan, 4.9 and phase 3 step 2).
//
// A component that is done on Slint (`platforms.slint` in its spec) must match the spec exactly: any mismatch fails the
// conformance test. A component that is not done only reports.

/// One kind of mismatch between a spec and the Slint component. The order is the order of the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    MissingProp,
    ExtraProp,
    TypeMismatch,
    DefaultMismatch,
    MissingCallback,
    ExtraCallback,
    MissingSlot,
    MissingPart,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::MissingProp => "missing prop",
            Kind::ExtraProp => "extra prop",
            Kind::TypeMismatch => "type mismatch",
            Kind::DefaultMismatch => "default mismatch",
            Kind::MissingCallback => "missing callback",
            Kind::ExtraCallback => "extra callback",
            Kind::MissingSlot => "missing slot",
            Kind::MissingPart => "missing part",
        }
    }
}

/// The read-only state a trigger exposes to the overlay that owns it (the spec's `trigger` slot context): not component API.
const TRIGGER_STATE: &[&str] = &["hovered", "focused", "pressed"];

/// The callbacks a trigger component (Button...) implements for the overlay that owns it (the same slot context): not
/// component API either.
const TRIGGER_CALLBACKS: &[&str] = &["activated", "restore-focus"];

/// Marker of the compile error for a component with a typed slot, which the interpreter cannot load on its own.
const TYPED_SLOT_ERROR: &str = "Typed slot";

/// Whether a spec prop applies to Slint: no `platforms` list, or one that names `slint`.
fn applies_to_slint(prop: &Json) -> bool {
    prop["platforms"]
        .as_array()
        .is_none_or(|list| list.iter().any(|p| p.as_str() == Some("slint")))
}

/// The Slint type a spec type maps to (parity plan, 4.1), or None when the check does not know the mapping. Enums and
/// named types are `Other` and `Struct` in the interpreter; an enum is not told apart from another `Other` type.
fn expected_type(ty: &Json, models: &BTreeSet<String>) -> Option<ValueType> {
    match ty {
        Json::String(s) => match s.as_str() {
            "string" | "icon" | "date" | "time" => Some(ValueType::String),
            "bool" => Some(ValueType::Bool),
            "int" | "float" | "number" | "length" | "lengthOrPercent" => Some(ValueType::Number),
            "palette" | "size" | "CheckState" | "AudioRepeatMode" => Some(ValueType::Other),
            s if s.starts_with('[') => Some(ValueType::Model),
            s if models.contains(s) => Some(ValueType::Struct),
            _ => None,
        },
        Json::Object(o) if o.contains_key("enum") => Some(ValueType::Other),
        _ => None,
    }
}

/// Whether a Slint value equals a spec default. None when the pair is not comparable (objects, models, a null default).
fn same_default(spec: &Json, slint: &Value) -> Option<bool> {
    Some(match (spec, slint) {
        (Json::String(s), Value::String(v)) => s.as_str() == v.as_str(),
        // The generator writes a value that is a Slint keyword (`color`) as `v-color`.
        (Json::String(s), Value::EnumerationValue(_, variant)) => {
            kebab(s) == variant.strip_prefix("v-").unwrap_or(variant)
        }
        (Json::Bool(b), Value::Bool(v)) => *b == *v,
        (Json::Number(n), Value::Number(v)) => n.as_f64().is_some_and(|n| (n - *v).abs() < 1e-6),
        _ => return None,
    })
}

/// The `@rimelight_ui/...` or `@rimelight_shell/...` import path of a file under those libraries.
fn import_path(file: &Path) -> Option<String> {
    let file = file.canonicalize().ok()?;
    LIBRARIES.into_iter().find_map(|(lib, dir)| {
        let dir = Path::new(dir).canonicalize().ok()?;
        let rel = file.strip_prefix(&dir).ok()?;
        Some(format!(
            "@{lib}/{}",
            rel.to_string_lossy().replace('\\', "/")
        ))
    })
}

/// Compiles one export of a library file on the interpreter and returns its definition. The source re-exports the name,
/// so the definition is the real component, not a copy.
fn load(import: &str, name: &str) -> Result<ComponentDefinition, String> {
    let source = format!("import {{ {name} }} from \"{import}\";\nexport {{ {name} }}\n");
    let compiled = harness::compile_source(&source, &format!("probe-{}", kebab(name)))?;
    compiled
        .component(name)
        .ok_or_else(|| format!("{name} is not exported"))
}

/// Replaces comments and string literals with spaces, so a scan of the text sees only code.
fn blank_comments_and_strings(src: &str) -> String {
    let chars: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < chars.len() {
        let next = chars.get(i + 1).copied();
        match (chars[i], next) {
            ('/', Some('/')) => {
                while i < chars.len() && chars[i] != '\n' {
                    out.push(' ');
                    i += 1;
                }
            }
            ('/', Some('*')) => {
                out.push_str("  ");
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    out.push(' ');
                    i += 1;
                }
                out.push_str("  ");
                i += 2;
            }
            ('"', _) => {
                out.push(' ');
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    let skip = if chars[i] == '\\' { 2 } else { 1 };
                    out.push_str(&" ".repeat(skip));
                    i += skip;
                }
                out.push(' ');
                i += 1;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

fn skip_space(chars: &[char], i: &mut usize) {
    while chars.get(*i).is_some_and(|c| c.is_whitespace()) {
        *i += 1;
    }
}

fn read_word(chars: &[char], i: &mut usize) -> String {
    let start = *i;
    while chars.get(*i).copied().is_some_and(is_ident) {
        *i += 1;
    }
    chars[start..*i].iter().collect()
}

/// The public API of `export component <name>` read from Slint source text: the kebab names of its `in`, `in-out` and
/// `out` properties and of its callbacks. Plain `property` is private and skipped. None when the component is not found.
fn source_api(src: &str, name: &str) -> Option<(BTreeSet<String>, BTreeSet<String>)> {
    let code = blank_comments_and_strings(src);
    let header = format!("component {name}");
    let start = code.match_indices(&header).find_map(|(at, _)| {
        let after = code[at + header.len()..].chars().next();
        (code[..at].trim_end().ends_with("export") && !after.is_some_and(is_ident))
            .then_some(at + header.len())
    })?;
    let open = start + code[start..].find('{')?;
    let chars: Vec<char> = code[open..].chars().collect();
    let (mut props, mut callbacks) = (BTreeSet::new(), BTreeSet::new());
    let (mut depth, mut i) = (0usize, 0usize);
    while i < chars.len() {
        match chars[i] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            c if depth == 1 && is_ident(c) && (i == 0 || !is_ident(chars[i - 1])) => {
                let word = read_word(&chars, &mut i);
                skip_space(&chars, &mut i);
                let mut peek = i;
                match word.as_str() {
                    "in" | "in-out" | "out" if read_word(&chars, &mut peek) == "property" => {
                        read_word(&chars, &mut i);
                        skip_space(&chars, &mut i);
                        if chars.get(i) == Some(&'<') {
                            let mut angle = 0;
                            while i < chars.len() {
                                match chars[i] {
                                    '<' => angle += 1,
                                    '>' if chars[i - 1] != '-' => angle -= 1,
                                    _ => {}
                                }
                                i += 1;
                                if angle == 0 {
                                    break;
                                }
                            }
                            skip_space(&chars, &mut i);
                        }
                        props.insert(read_word(&chars, &mut i).replace('_', "-"));
                    }
                    "callback" => {
                        callbacks.insert(read_word(&chars, &mut i).replace('_', "-"));
                    }
                    _ => {}
                }
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    Some((props, callbacks))
}

/// Checks one spec against its Slint component. `Err` means the component could not be loaded at all; `Ok` holds
/// every mismatch found (possibly none) and whether the component was checked from its source text, which happens
/// for a component with a typed slot (the interpreter cannot compile it alone). A source check compares names only.
fn check_spec(
    path: &Path,
    spec: &Json,
    files: &[PathBuf],
) -> Result<(Vec<(Kind, String)>, bool), String> {
    let entry = entry_of(path, spec);
    let file = find_slint(files, &entry).ok_or_else(|| {
        format!(
            "no Slint file in the component libraries named {}",
            slint_names(&entry).join(" or ")
        )
    })?;
    let import = import_path(&file).ok_or_else(|| {
        format!(
            "{} is outside the rimelight_ui and rimelight_shell libraries",
            file.display()
        )
    })?;
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let (actual, callbacks, instance, from_source) = match load(&import, &entry.name) {
        Ok(definition) => {
            let instance = definition
                .create()
                .map_err(|e| format!("creating an instance failed: {e}"))?;
            let actual: BTreeMap<String, ValueType> = definition.properties().collect();
            (
                actual,
                definition.callbacks().collect::<BTreeSet<String>>(),
                Some(instance),
                false,
            )
        }
        Err(e) if e.contains(TYPED_SLOT_ERROR) => {
            let (props, callbacks) = source_api(&text, &entry.name).ok_or_else(|| {
                format!(
                    "typed slot, and no `export component {}` in {}",
                    entry.name,
                    file.display()
                )
            })?;
            // Without types: the type check below finds nothing to compare.
            (
                props.into_iter().map(|p| (p, ValueType::Void)).collect(),
                callbacks,
                None,
                true,
            )
        }
        Err(e) => return Err(e),
    };
    let models: BTreeSet<String> = spec["model"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str().map(str::to_string))
        .collect();
    let props: Vec<&Json> = spec["props"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| applies_to_slint(p))
        .collect();
    let controlled: Vec<&Json> = spec["controlled"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();

    // A function-valued prop (type "callback") is a Slint callback, with a `has-` flag saying the caller set it.
    let function_props: BTreeSet<String> = props
        .iter()
        .filter(|p| p["type"] == "callback")
        .filter_map(|p| p["name"].as_str())
        .map(kebab)
        .collect();
    let spec_props: BTreeSet<String> = props
        .iter()
        .filter(|p| p["type"] != "callback")
        .filter_map(|p| p["name"].as_str())
        .chain(controlled.iter().filter_map(|c| c["prop"].as_str()))
        // A slot the spec maps to a Slint property (Kbd and Label carry their text in `text`).
        .chain(
            spec["slots"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|slot| slot["slintProp"].as_str()),
        )
        .map(kebab)
        .collect();
    let mut out = Vec::new();

    // Props: presence in both directions, then type and default.
    for name in &spec_props {
        // Element geometry is built into every Slint element, so the interpreter does not list it as a property.
        let builtin_geometry = matches!(name.as_str(), "x" | "y" | "width" | "height");
        if !actual.contains_key(name) && !builtin_geometry {
            out.push((Kind::MissingProp, name.clone()));
        }
    }
    for name in actual.keys() {
        let is_set_flag = name
            .strip_prefix("has-")
            .is_some_and(|f| function_props.contains(f));
        if !spec_props.contains(name) && !is_set_flag && !TRIGGER_STATE.contains(&name.as_str()) {
            out.push((Kind::ExtraProp, name.clone()));
        }
    }
    for p in props.iter().filter(|_| !from_source) {
        let Some(raw) = p["name"].as_str() else {
            continue;
        };
        let (k, Some(have)) = (kebab(raw), actual.get(&kebab(raw))) else {
            continue;
        };
        if let Some(want) = expected_type(&p["type"], &models)
            && want != *have
        {
            out.push((
                Kind::TypeMismatch,
                format!(
                    "{k}: spec type {} expects {want:?}, Slint has {have:?}",
                    p["type"]
                ),
            ));
        }
    }
    let mut defaults: Vec<(String, &Json)> = props
        .iter()
        .filter_map(|p| Some((kebab(p["name"].as_str()?), &p["default"])))
        .collect();
    defaults.extend(
        controlled
            .iter()
            .filter_map(|c| Some((kebab(c["prop"].as_str()?), &c["default"]))),
    );
    for (k, want) in defaults {
        if want.is_null() {
            continue;
        }
        let Some(Ok(have)) = instance.as_ref().map(|i| i.get_property(&k)) else {
            continue;
        };
        if same_default(want, &have) == Some(false) {
            out.push((
                Kind::DefaultMismatch,
                format!("{k}: spec default {want}, Slint default {have:?}"),
            ));
        }
    }

    // Callbacks: each spec event, and the update callback of each controlled pair, must exist; nothing else may.
    let mut expected_callbacks: BTreeSet<String> = spec["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["name"].as_str())
        .map(kebab)
        .collect();
    for c in &controlled {
        if let Some(event) = c["event"].as_str() {
            expected_callbacks.insert(kebab(event));
        }
    }
    expected_callbacks.extend(function_props);
    for cb in &expected_callbacks {
        if !callbacks.contains(cb) {
            out.push((Kind::MissingCallback, cb.clone()));
        }
    }
    for cb in &callbacks {
        if !expected_callbacks.contains(cb) && !TRIGGER_CALLBACKS.contains(&cb.as_str()) {
            out.push((Kind::ExtraCallback, cb.clone()));
        }
    }

    // Slots: the interpreter does not expose slots, so a slot is found by its `slot <name>;` declaration in the
    // component's own file. The default slot (`children`) is `@children` and is not checked.
    for slot in spec["slots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| applies_to_slint(s))
    {
        let Some(name) = slot["name"].as_str() else {
            continue;
        };
        if name != "children" && !declares_slot(&text, &kebab(name)) {
            out.push((
                Kind::MissingSlot,
                format!("{name}: no `slot {}` in {}", kebab(name), file.display()),
            ));
        }
    }

    // Parts: each exported sub-component must load, from its own file when it has one, else from the component's file.
    for part in spec["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
    {
        let part_import = find_named(files, &format!("{}.slint", kebab(part)))
            .and_then(|f| import_path(f))
            .unwrap_or_else(|| import.clone());
        if let Err(e) = load(&part_import, part) {
            let first = e.lines().next().unwrap_or_default().to_string();
            out.push((Kind::MissingPart, format!("{part}: {first}")));
        }
    }

    Ok((out, from_source))
}

fn find_named<'a>(files: &'a [PathBuf], file_name: &str) -> Option<&'a PathBuf> {
    files
        .iter()
        .find(|f| f.file_name().is_some_and(|n| n == file_name))
}

/// One component of the report: its name, whether strict, whether it was checked from source, and its mismatches.
type ReportGroup = (String, bool, bool, Vec<(Kind, String)>);

/// Whether `text` declares `slot <name>` or the typed form `slot <Interface> <name>` (named slots, parity plan 4.4).
fn declares_slot(text: &str, name: &str) -> bool {
    text.match_indices("slot ").any(|(at, _)| {
        let rest = text[at + 5..].trim_start();
        let rest = if rest.starts_with('<') {
            rest.split_once('>')
                .map_or("", |(_, after)| after.trim_start())
        } else {
            rest
        };
        rest.strip_prefix(name)
            .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '-'))
    })
}

/// Report-mode conformance: the Slint components against the spec (parity plan, 4.9).
///
/// How to read the report. It is printed to stdout (run with `--nocapture` to see it live) and written to
/// `target/tmp/slint-conformance-report.txt` of this crate. The first line counts the components checked, the ones with
/// mismatches and the ones that could not be loaded. Then each component with a mismatch, one line per finding:
/// `missing prop`, `extra prop` (a property the spec does not list), `type mismatch`, `default mismatch`,
/// `missing callback` (a spec event, or the `update-x` of a controlled pair), `extra callback`, `missing slot` (text
/// check of the component file) and `missing part`. Components not loaded are listed with the reason: no Slint file yet,
/// or a load error. The test fails only on harness errors: a spec that cannot be read, a component marked `done` on
/// Slint that the interpreter cannot load, It also fails when a component done on Slint has a mismatch.
#[test]
fn slint_conformance_report() {
    // A platform may already be installed by another test in this binary; creating an instance needs one.
    let _ = harness::install_headless();
    let files = library_files();

    let spec_list = spec_values();
    let mut harness_errors = Vec::new();

    let mut checked = 0;
    let mut groups: Vec<ReportGroup> = Vec::new();
    let mut not_loaded = Vec::new();
    let mut failing = Vec::new();
    for (path, spec) in &spec_list {
        if spec["excluded"]["platform"] == "slint" {
            continue;
        }
        let name = entry_of(path, spec).name;
        let done = spec["platforms"]["slint"] == true;
        match check_spec(path, spec, &files) {
            Ok((mut findings, from_source)) => {
                checked += 1;
                if findings.is_empty() {
                    continue;
                }
                findings.sort_by_key(|(kind, _)| *kind);
                if done {
                    failing.push(name.clone());
                }
                groups.push((name, done, from_source, findings));
            }
            Err(reason) if done => {
                harness_errors.push(format!("{name} is done on Slint but {reason}"))
            }
            Err(reason) => not_loaded.push(format!("{name}: {reason}")),
        }
    }

    let mut report = format!(
        "Slint conformance report: {checked} components checked, {} with mismatches, {} not loaded\n",
        groups.len(),
        not_loaded.len()
    );
    for (name, strict, from_source, findings) in &groups {
        let strict = if *strict { "strict" } else { "report" };
        let source = if *from_source {
            ", checked from source (typed slot)"
        } else {
            ""
        };
        report.push_str(&format!("\n== {name} ({strict}{source})\n"));
        for (kind, detail) in findings {
            report.push_str(&format!("  {}: {detail}\n", kind.label()));
        }
    }
    report.push_str(&format!("\n== Not loaded ({})\n", not_loaded.len()));
    for line in &not_loaded {
        report.push_str(&format!("  {line}\n"));
    }
    report.push_str(&format!("\n== Harness errors ({})\n", harness_errors.len()));
    for line in &harness_errors {
        report.push_str(&format!("  {line}\n"));
    }

    let out_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("slint-conformance-report.txt");
    std::fs::write(&out_path, &report)
        .unwrap_or_else(|e| panic!("write {}: {e}", out_path.display()));
    print!("{report}");
    println!("report written to {}", out_path.display());

    assert!(
        harness_errors.is_empty(),
        "{} harness error(s), see the report:\n{}",
        harness_errors.len(),
        harness_errors.join("\n")
    );
    assert!(
        failing.is_empty(),
        "components done on Slint have mismatches, see the report: {}",
        failing.join(", ")
    );
}

#[test]
fn source_api_reads_public_names_only() {
    let src = r#"
        // export component Tip { in property <int> comment-only; }
        export component Other { in property <int> wrong; }
        export component Tip inherits Rectangle {
            in property <string> text: "in property <int> in-string";
            in-out property <{ a: int, b: string }> shape;
            out property <length> total-width;
            in property <(int) -> bool> test_fn;
            property <int> private-one;
            /* callback hidden(); */
            callback opened(int);
            pure callback measure() -> length;
            slot trigger: Rectangle;
            Rectangle {
                in property <int> nested;
                callback nested-cb();
            }
        }
        export component Tip2 { in property <int> after; }
    "#;
    let (props, callbacks) = source_api(src, "Tip").expect("Tip is found");
    let props: Vec<&str> = props.iter().map(String::as_str).collect();
    assert_eq!(props, ["shape", "test-fn", "text", "total-width"]);
    let callbacks: Vec<&str> = callbacks.iter().map(String::as_str).collect();
    assert_eq!(callbacks, ["measure", "opened"]);
    assert!(source_api(src, "Missing").is_none());
}

/// The generated stories come from the design data (`rimelight_design::stories_data`, markup in its `ui/generated/stories`).
/// Each must be a registry story, and `ui/gallery.slint` must import its component from the generated markup and show it
/// at the story's registry index.
#[test]
fn generated_stories_are_registered_and_shown() {
    let markup = std::fs::read_to_string(Path::new(harness::UI_DIR).join("gallery.slint"))
        .expect("read ui/gallery.slint");
    let mut problems = Vec::new();
    for story in rimelight_design::stories_data::STORIES {
        let component = story.slint_component;
        let import =
            format!("import {{ {component} }} from \"@rimelight_design/generated/stories/");
        if !markup.contains(&import) {
            problems.push(format!(
                "{}: gallery.slint does not import {component}",
                story.id
            ));
        }
        match STORIES.iter().position(|s| s.id == story.id) {
            None => problems.push(format!("{}: not in the registry", story.id)),
            Some(index) => {
                let shown = format!("if root.story == {index} : {component} ");
                if !markup.contains(&shown) {
                    problems.push(format!(
                        "{}: gallery.slint does not show {component} at story {index}",
                        story.id
                    ));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "{} generated story problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// The spec claims what exists for each component (the `files` and `story` keys of `spec/components/*.json`); this test
/// checks the claims against this repository. For every spec component:
///
/// - the route `components/<kebab name>` is in the design data's route list and in the registry;
/// - a component excluded from Slint claims no Slint files, any other claims a non-empty list and each path exists;
/// - the story it claims has Slint markup on this side: a generated story is in the design data and shown by
///   `ui/gallery.slint` (`generated_stories_are_registered_and_shown`), a story whose spec file says `slintMarkup:
///   "hand-written"` is a registry story with markup. A component excluded from Slint has no Slint story.
///
/// Every missing thing is listed in the failure message.
#[test]
fn spec_claims_exist_on_slint() {
    let root = repo_root();
    let stories_dir = Path::new(rimelight_design::UI_DIR).join("../../spec/stories");
    let routes: BTreeSet<&str> = rimelight_design::stories_data::ROUTES
        .iter()
        .map(|route| route.id)
        .collect();
    let generated: BTreeSet<&str> = rimelight_design::stories_data::STORIES
        .iter()
        .map(|story| story.id)
        .collect();
    let mut problems = Vec::new();
    for (_, spec) in spec_values() {
        let name = spec["name"].as_str().unwrap_or_default();
        let id = format!("components/{}", kebab(name));
        let excluded = spec["excluded"]["platform"].as_str() == Some("slint");
        if !routes.contains(id.as_str()) {
            problems.push(format!("{name}: no route {id} in the design data"));
        }
        if !STORIES.iter().any(|story| story.id == id) {
            problems.push(format!("{name}: no registry entry {id}"));
        }
        match (&spec["files"]["slint"], excluded) {
            (Json::Null, true) => {}
            (Json::Null, false) => problems.push(format!("{name}: no Slint files claimed")),
            (_, true) => problems.push(format!(
                "{name}: claims Slint files but is excluded from Slint"
            )),
            (Json::Array(files), false) if !files.is_empty() => {
                for file in files.iter().filter_map(Json::as_str) {
                    if !root.join(file).is_file() {
                        problems.push(format!("{name}: Slint file {file} does not exist"));
                    }
                }
            }
            _ => problems.push(format!(
                "{name}: files.slint is not a non-empty list of paths"
            )),
        }
        if spec["story"].as_str() != Some(id.as_str()) {
            problems.push(format!(
                "{name}: claims the story {}, expected {id}",
                spec["story"]
            ));
        }
        if excluded {
            continue;
        }
        let story_file = stories_dir.join(format!("{}.json", kebab(name)));
        let story: Json = match std::fs::read_to_string(&story_file) {
            Ok(text) => serde_json::from_str(&text)
                .unwrap_or_else(|e| panic!("parse {}: {e}", story_file.display())),
            Err(_) => {
                problems.push(format!("{name}: no story file {}", story_file.display()));
                continue;
            }
        };
        let with_markup = STORIES[..markup_count()].iter().any(|story| story.id == id);
        if story["slintMarkup"].as_str() == Some("hand-written") {
            if generated.contains(id.as_str()) {
                problems.push(format!("{name}: a hand-written story is also generated"));
            }
            if !with_markup {
                problems.push(format!(
                    "{name}: the hand-written story {id} has no markup in the registry"
                ));
            }
        } else if !generated.contains(id.as_str()) || !with_markup {
            problems.push(format!(
                "{name}: the generated story {id} is not registered with markup"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "{} claim problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
}
