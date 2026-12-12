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

use rimelight_gallery::harness;
use rimelight_gallery::registry::{STORIES, Section};
use serde_json::Value as Json;
use slint_interpreter::{ComponentDefinition, Value, ValueType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Done on Slint but shown by another component's story: (component name, story id).
const COVERED_BY: &[(&str, &str)] = &[
    ("Rail", "shell/rail-sidebar"),
    ("Sidebar", "shell/rail-sidebar"),
    ("TabBar", "shell/tabs-split"),
    ("SplitPane", "shell/tabs-split"),
    ("TabStrip", "components/tabs"),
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
        slint_done: spec["platforms"]["slint"] == "done",
        excluded: !spec["excluded"].is_null(),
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

// Slint conformance (parity plan, 4.9 and phase 3 step 2).
//
// Components by tier, from the phase 5 table (parity plan, section 6). Names are spec names. SplitPane, Tray and
// AttachmentTile are in that table but have no spec file yet, so they are left out.
const TIERS: &[(u8, &[&str])] = &[
    (
        1,
        &[
            "Button", "Icon", "Link", "Badge", "Chip", "Kbd", "Avatar", "AvatarGroup", "Separator", "Spinner",
            "Skeleton", "Progress", "Meter", "Tooltip", "Label",
        ],
    ),
    (
        2,
        &[
            "Input", "Textarea", "InputNumber", "InputPin", "InputTags", "InputDate", "InputTime", "Select", "InputMenu",
            "Checkbox", "CheckboxGroup", "RadioGroup", "Switch", "Slider", "FormField", "Fieldset", "FieldGroup", "Form",
            "Search",
        ],
    ),
    (
        3,
        &[
            "Popover", "HoverCard", "DropdownMenu", "ContextMenu", "Modal", "Confirm", "Slideover", "Toast", "Toaster",
            "Banner", "Callout", "CommandPalette",
        ],
    ),
    (
        4,
        &[
            "Handle", "Card", "Accordion", "Collapsible", "Tabs", "Table", "Tree", "Listbox", "Pagination", "Breadcrumb",
            "NavigationMenu", "Stepper", "Timeline", "Calendar", "Empty", "Error", "ScrollArea", "Splitter",
        ],
    ),
    (
        5,
        &[
            "SettingsModal", "SettingsSection", "SettingsRow", "Container", "Main", "Page", "PageHeader", "PageBody",
            "PageAside", "PageSection", "PageState", "Header", "Footer", "Sidebar", "Rail", "StatusBar", "TabBar",
        ],
    ),
    (
        6,
        &[
            "Chart", "Carousel", "Marquee", "Tour", "Chat", "ChatMessage", "ChatMessages", "ChatPalette", "ChatPrompt",
            "ChatPromptSubmit", "ChatReasoning", "ChatShimmer", "ChatTool", "Editor", "Prose", "Rating", "InputRating",
            "Knob", "Gamepad", "Keyboard", "QrCode", "Share", "User", "ColorArea", "ColorField", "ColorPicker",
            "ColorSlider", "FileUpload", "FileTile", "Image", "ImageViewer", "Video", "Audio",
        ],
    ),
    (
        7,
        &[
            "Stat", "ActivityFeed", "Tile", "RecentList", "FilterBar", "DescriptionList", "ViewSwitcher", "PresenceDot",
            "StatusDot",
        ],
    ),
];

/// Tiers whose components fail the conformance test on any mismatch. Other tiers only report. Phase 5 switches a
/// tier to failing mode by adding its number here once the tier is migrated.
const FAILING_TIERS: &[u8] = &[1];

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

/// Whether a spec prop applies to Slint: no `platforms` list, or one that names `slint`.
/// The read-only state a trigger exposes to the overlay that owns it (the spec's `trigger` slot context): not component API.
const TRIGGER_STATE: &[&str] = &["hovered", "focused", "pressed"];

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
        (Json::String(s), Value::EnumerationValue(_, variant)) => kebab(s) == *variant,
        (Json::Bool(b), Value::Bool(v)) => *b == *v,
        (Json::Number(n), Value::Number(v)) => n.as_f64().is_some_and(|n| (n - *v).abs() < 1e-6),
        _ => return None,
    })
}

/// The `@rimelight_ui/...` or `@rimelight_shell/...` import path of a file under those libraries.
fn import_path(file: &Path) -> Option<String> {
    let file = file.canonicalize().ok()?;
    [
        ("rimelight_ui", rimelight_ui::UI_DIR),
        ("rimelight_shell", rimelight_shell::UI_DIR),
    ]
    .into_iter()
    .find_map(|(lib, dir)| {
        let dir = Path::new(dir).canonicalize().ok()?;
        let rel = file.strip_prefix(&dir).ok()?;
        Some(format!("@{lib}/{}", rel.to_string_lossy().replace('\\', "/")))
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

/// Checks one spec against its Slint component. `Err` means the component could not be loaded at all; `Ok` holds
/// every mismatch found (possibly none).
fn check_spec(path: &Path, spec: &Json, files: &[PathBuf]) -> Result<Vec<(Kind, String)>, String> {
    let entry = entry_of(path, spec);
    let file = find_slint(files, &entry)
        .ok_or_else(|| format!("no Slint file under packages/ui named {}", slint_names(&entry).join(" or ")))?;
    let import = import_path(&file)
        .ok_or_else(|| format!("{} is outside the rimelight_ui and rimelight_shell libraries", file.display()))?;
    let definition = load(&import, &entry.name)?;
    let instance = definition
        .create()
        .map_err(|e| format!("creating an instance failed: {e}"))?;

    let actual: BTreeMap<String, ValueType> = definition.properties().collect();
    let callbacks: BTreeSet<String> = definition.callbacks().collect();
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
    let controlled: Vec<&Json> = spec["controlled"].as_array().into_iter().flatten().collect();

    let spec_props: BTreeSet<String> = props
        .iter()
        .filter_map(|p| p["name"].as_str())
        .chain(controlled.iter().filter_map(|c| c["prop"].as_str()))
        .map(kebab)
        .collect();
    let mut out = Vec::new();

    // Props: presence in both directions, then type and default.
    for name in &spec_props {
        if !actual.contains_key(name) {
            out.push((Kind::MissingProp, name.clone()));
        }
    }
    for name in actual.keys() {
        if !spec_props.contains(name) && !TRIGGER_STATE.contains(&name.as_str()) {
            out.push((Kind::ExtraProp, name.clone()));
        }
    }
    for p in &props {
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
                format!("{k}: spec type {} expects {want:?}, Slint has {have:?}", p["type"]),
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
        let Ok(have) = instance.get_property(&k) else {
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
    for cb in &expected_callbacks {
        if !callbacks.contains(cb) {
            out.push((Kind::MissingCallback, cb.clone()));
        }
    }
    for cb in &callbacks {
        if !expected_callbacks.contains(cb) {
            out.push((Kind::ExtraCallback, cb.clone()));
        }
    }

    // Slots: the interpreter does not expose slots, so a slot is found by its `slot <name>;` declaration in the
    // component's own file. The default slot (`children`) is `@children` and is not checked.
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    for slot in spec["slots"].as_array().into_iter().flatten().filter(|s| applies_to_slint(s)) {
        let Some(name) = slot["name"].as_str() else {
            continue;
        };
        if name != "children" && !text.contains(&format!("slot {}", kebab(name))) {
            out.push((
                Kind::MissingSlot,
                format!("{name}: no `slot {}` in {}", kebab(name), file.display()),
            ));
        }
    }

    // Parts: each exported sub-component must load, from its own file when it has one, else from the component's file.
    for part in spec["parts"].as_array().into_iter().flatten().filter_map(Json::as_str) {
        let part_import = find_named(files, &format!("{}.slint", kebab(part)))
            .and_then(|f| import_path(f))
            .unwrap_or_else(|| import.clone());
        if let Err(e) = load(&part_import, part) {
            let first = e.lines().next().unwrap_or_default().to_string();
            out.push((Kind::MissingPart, format!("{part}: {first}")));
        }
    }

    Ok(out)
}

fn find_named<'a>(files: &'a [PathBuf], file_name: &str) -> Option<&'a PathBuf> {
    files
        .iter()
        .find(|f| f.file_name().is_some_and(|n| n == file_name))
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
/// Slint that the interpreter cannot load, or a tier table name that is not a spec. It also fails when a component in a
/// tier listed in [`FAILING_TIERS`] has a mismatch.
#[test]
fn slint_conformance_report() {
    // A platform may already be installed by another test in this binary; creating an instance needs one.
    let _ = harness::install_headless();
    let root = repo_root();
    let mut files = Vec::new();
    slint_files(&root.join("packages/ui"), &mut files);

    let spec_list = spec_values();
    let spec_names: BTreeSet<String> = spec_list
        .iter()
        .map(|(path, spec)| entry_of(path, spec).name)
        .collect();
    let mut harness_errors = Vec::new();
    for (tier, names) in TIERS {
        for name in *names {
            if !spec_names.contains(*name) {
                harness_errors.push(format!("tier {tier} lists {name}, which has no spec"));
            }
        }
    }
    let tier_of = |name: &str| {
        TIERS
            .iter()
            .find(|(_, names)| names.contains(&name))
            .map(|(tier, _)| *tier)
    };

    let mut checked = 0;
    let mut groups: Vec<(String, Option<u8>, Vec<(Kind, String)>)> = Vec::new();
    let mut not_loaded = Vec::new();
    let mut failing = Vec::new();
    for (path, spec) in &spec_list {
        if spec["platforms"]["slint"] == "excluded" || spec["excluded"]["platform"] == "slint" {
            continue;
        }
        let name = entry_of(path, spec).name;
        let tier = tier_of(name.as_str());
        let done = spec["platforms"]["slint"] == "done";
        match check_spec(path, spec, &files) {
            Ok(mut findings) => {
                checked += 1;
                if findings.is_empty() {
                    continue;
                }
                findings.sort_by_key(|(kind, _)| *kind);
                if tier.is_some_and(|t| FAILING_TIERS.contains(&t)) {
                    failing.push(name.clone());
                }
                groups.push((name, tier, findings));
            }
            Err(reason) if done => harness_errors.push(format!("{name} is done on Slint but {reason}")),
            Err(reason) => not_loaded.push(format!("{name}: {reason}")),
        }
    }

    let mut report = format!(
        "Slint conformance report: {checked} components checked, {} with mismatches, {} not loaded\n",
        groups.len(),
        not_loaded.len()
    );
    for (name, tier, findings) in &groups {
        let tier = tier.map_or_else(|| "untiered".to_string(), |t| format!("tier {t}"));
        report.push_str(&format!("\n== {name} ({tier})\n"));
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
        "components in a failing tier have mismatches, see the report: {}",
        failing.join(", ")
    );
}

/// The Tier 1 stories come from the design data (`rimelight_design::stories_data`, markup in its `ui/generated/stories`).
/// Each must be a registry story, and `ui/gallery.slint` must import its component from the generated markup and show it
/// at the story's registry index.
#[test]
fn generated_stories_are_registered_and_shown() {
    let markup = std::fs::read_to_string(Path::new(harness::UI_DIR).join("gallery.slint"))
        .expect("read ui/gallery.slint");
    let mut problems = Vec::new();
    for story in rimelight_design::stories_data::STORIES {
        let component = story.slint_component;
        let import = format!("import {{ {component} }} from \"@rimelight_design/generated/stories/");
        if !markup.contains(&import) {
            problems.push(format!("{}: gallery.slint does not import {component}", story.id));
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
