//! The gallery harness on the Slint interpreter (decision 0044). It compiles `ui/dev.slint` at run time and builds the
//! `GalleryWindow` or the `FoundationsWindow` from options. An app's stories come in through the `@app_stories` library
//! path (see [`compile`]). It runs the window with live reload. The headless platform ([`install_headless`]) is for the
//! tests, which render every story and refuse a blank frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::Wake;
use std::task::{Context, Poll, Waker};
use std::thread::{self, Thread};
use std::time::{Duration, SystemTime};

use rimelight_ui_kit::table;
use rimelight_ui_kit::theme::{Mode, TextScale};
use slint::ComponentHandle as _;
use slint_interpreter::{CompilationResult, Compiler, ComponentInstance, Value};

use crate::nav;
use crate::registry::{self, AfterRender, AppStory, Section, Selection};
use crate::values::{enumeration, field, flag, list, number, record};

/// The markup folder of the gallery. The gallery reads it at run time, so a markup edit needs no cargo build.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// The folder `@app_stories` maps to when no app stories are given: an `AppStories` that draws nothing.
const NO_APP_STORIES: &str = "no-app-stories";

/// The library path that maps to an app's story folder: `@app_stories/stories.slint`.
const APP_LIBRARY: &str = "app_stories";

/// A rendered frame with fewer distinct colours than this is blank (the render test refuses it).
pub const MIN_DISTINCT_COLOURS: usize = 8;

/// The row count of the List and Table gallery stories (P0.17 batch 5, the 10,000-row target).
pub const GALLERY_ROWS: usize = 10_000;

/// The viewport frame: desktop fills the content area; tablet and phone are fixed widths (768 and 390 logical px).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Viewport {
    Desktop,
    Tablet,
    Phone,
}

impl Viewport {
    /// The index the markup reads: 0 desktop, 1 tablet, 2 phone.
    pub fn index(self) -> i32 {
        match self {
            Viewport::Desktop => 0,
            Viewport::Tablet => 1,
            Viewport::Phone => 2,
        }
    }

    pub fn parse(text: &str) -> Option<Viewport> {
        match text {
            "desktop" => Some(Viewport::Desktop),
            "tablet" => Some(Viewport::Tablet),
            "phone" => Some(Viewport::Phone),
            _ => None,
        }
    }

    fn from_index(index: i32) -> Viewport {
        match index {
            1 => Viewport::Tablet,
            2 => Viewport::Phone,
            _ => Viewport::Desktop,
        }
    }
}

/// Everything the window starts with. Defaults match the gallery's own defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Show the foundations sheet (S1) instead of the gallery. Only the theme, locale, text scale and size apply.
    pub foundations: bool,
    pub selection: Selection,
    pub theme: Mode,
    pub portuguese: bool,
    pub viewport: Viewport,
    pub scale: TextScale,
    pub reduced_motion: bool,
    pub size: (u32, u32),
    /// The app's story folder (`--stories`), or None for the built-in stories only.
    pub app_dir: Option<PathBuf>,
    /// The app's stories, read from `app_dir` (see [`registry::load_app_stories`]). They are listed after the built-ins.
    pub apps: Vec<AppStory>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            foundations: false,
            selection: Selection {
                story: 0,
                variant: 0,
            },
            theme: Mode::System,
            portuguese: false,
            viewport: Viewport::Desktop,
            scale: TextScale::P100,
            reduced_motion: false,
            size: (1280, 800),
            app_dir: None,
            apps: Vec::new(),
        }
    }
}

impl Options {
    /// The number of selectable stories: the built-in ones, then the app's.
    pub fn story_count(&self) -> usize {
        registry::total(&self.apps)
    }

    /// The same options with a selection that exists (a reload can follow a change of the app's stories).
    fn checked(mut self) -> Options {
        let story = self.selection.story.min(self.story_count() - 1);
        self.selection.story = story;
        if self.selection.variant >= registry::variant_count(story, &self.apps) {
            self.selection.variant = 0;
        }
        self
    }
}

/// The development entry point the interpreter compiles: the crate's `slint-project.json`, whose `main` is `ui/dev.slint`.
/// The project file sets the edition and the experimental features.
pub fn dev_slint() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("slint-project.json")
}

/// Compiles `ui/dev.slint` (through the project file, see [`dev_slint`]), with `@app_stories` mapped to the app's story
/// folder, or to the empty stub `ui/no-app-stories` when there is none. On an error, returns every error diagnostic, one
/// per line.
pub fn compile(app_dir: Option<&Path>) -> Result<CompilationResult, String> {
    let stories = app_dir.map_or_else(|| Path::new(UI_DIR).join(NO_APP_STORIES), Path::to_path_buf);
    let mut compiler = Compiler::default();
    compiler.set_library_paths(library_paths(stories));
    let result = block_on(compiler.build_from_path(dev_slint()));
    check_errors(result)
}

/// Compiles `source` as a project of its own, with the same library paths as [`compile`] and the experimental features
/// of the crate's project file (a plain `build_from_source` ignores project files). The source and its project file are
/// written to `target/tmp/probe/<name>`. The conformance test uses it to import one component at a time.
pub fn compile_source(source: &str, name: &str) -> Result<CompilationResult, String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/probe")
        .join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let main = dir.join(format!("{name}.slint"));
    let project = dir.join("slint-project.json");
    std::fs::write(&main, source).map_err(|e| format!("write {}: {e}", main.display()))?;
    let json = format!(
        "{{\"edition\": \"1.19\", \"main\": \"{name}.slint\", \"experimental-features\": [\"named-slots\", \"interfaces\"]}}"
    );
    std::fs::write(&project, json).map_err(|e| format!("write {}: {e}", project.display()))?;
    let mut compiler = Compiler::default();
    compiler.set_library_paths(library_paths(Path::new(UI_DIR).join(NO_APP_STORIES)));
    let result = block_on(compiler.build_from_path(project));
    check_errors(result)
}

/// The library paths every compile uses.
fn library_paths(stories: PathBuf) -> HashMap<String, PathBuf> {
    // `@rimelight_design/tokens.slint` resolves to the design tokens markup (packages/design in the web monorepo).
    // `@rimelight_ui/...` resolves to the shared component library (rimelight-rs, ST2.3), `@rimelight_shell/...` to the shared shell (ST2.5a).
    HashMap::from([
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
        (APP_LIBRARY.to_string(), stories),
    ])
}

/// Turns a compile result with errors into one message, one error per line.
fn check_errors(result: CompilationResult) -> Result<CompilationResult, String> {
    if result.has_errors() {
        let lines: Vec<String> = result
            .diagnostics()
            .filter(|d| d.level() == slint_interpreter::DiagnosticLevel::Error)
            .map(|d| d.to_string())
            .collect();
        return Err(lines.join("\n"));
    }
    Ok(result)
}

/// Wakes the thread that is blocked in [`block_on`].
struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future to completion on the current thread. The compile future only needs the thread to park between polls.
fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

fn set(ui: &ComponentInstance, name: &str, value: Value) {
    if let Err(e) = ui.set_property(name, value) {
        panic!("gallery property {name}: {e}");
    }
}

fn get(ui: &ComponentInstance, name: &str) -> Value {
    ui.get_property(name)
        .unwrap_or_else(|e| panic!("gallery property {name}: {e}"))
}

/// An int property of the window.
pub fn get_int(ui: &ComponentInstance, name: &str) -> i32 {
    f64::try_from(get(ui, name)).unwrap_or_default() as i32
}

/// Builds the window with the options applied. Does not show it.
pub fn build(compiled: &CompilationResult, options: &Options) -> Result<ComponentInstance, String> {
    let name = if options.foundations {
        "FoundationsWindow"
    } else {
        "GalleryWindow"
    };
    let definition = compiled
        .component(name)
        .ok_or_else(|| format!("the markup exports no {name}"))?;
    let ui = definition
        .create()
        .map_err(|e| format!("could not create the {name}: {e}"))?;
    set_mode(&ui, options.theme);
    set_text_scale(&ui, options.scale);
    ui.window().set_size(slint::LogicalSize::new(
        options.size.0 as f32,
        options.size.1 as f32,
    ));
    // The Ui and Router globals (the utility language) apply to both windows. The frame is the window for desktop and
    // the fixed widths for tablet and phone (the sidebar is not subtracted, so desktop is an upper bound).
    let frame_width = match options.viewport {
        Viewport::Desktop => options.size.0 as f32,
        Viewport::Tablet => 768.0,
        Viewport::Phone => 390.0,
    };
    let frame_height = match options.viewport {
        Viewport::Desktop => options.size.1 as f32,
        Viewport::Tablet => 1024.0,
        Viewport::Phone => 844.0,
    };
    nav::wire_ui(&ui, frame_width, frame_height);
    nav::wire_ui_strings(&ui, options.portuguese);
    if options.foundations {
        set(&ui, "pt", Value::Bool(options.portuguese));
        return Ok(ui);
    }

    // Every window that shows a Select or a Menu wires their search callbacks (S6, S7), and a ColorPicker its hex parser.
    nav::wire_select(&ui);
    nav::wire_menu(&ui);
    nav::wire_layers(&ui);
    nav::wire_colour(&ui);
    nav::wire_models(&ui);
    set(&ui, "rows", list(sidebar_rows(&options.apps, &[])));
    set(&ui, "nav-items", list(sidebar_items(&options.apps, &[])));
    set(
        &ui,
        "story-rows",
        list(sidebar_story_rows(&options.apps, &[])),
    );
    // A section heading collapses or expands its stories: the rows are rebuilt without them.
    let collapsed: Rc<RefCell<Vec<String>>> = Rc::default();
    let apps = options.apps.clone();
    let weak = ui.as_weak();
    if let Err(e) = ui.set_callback("section-toggled", move |args| {
        let Some(ui) = weak.upgrade() else {
            return Value::default();
        };
        let index = args
            .first()
            .and_then(|v| f64::try_from(v.clone()).ok())
            .map_or(0, |v| v as usize);
        let rows = sidebar_rows(&apps, &collapsed.borrow());
        let Some(title) = rows.get(index).and_then(|row| text_of(field(row, "title"))) else {
            return Value::default();
        };
        {
            let mut names = collapsed.borrow_mut();
            if let Some(at) = names.iter().position(|name| *name == title) {
                names.remove(at);
            } else {
                names.push(title);
            }
        }
        let names = collapsed.borrow();
        set(&ui, "rows", list(sidebar_rows(&apps, &names)));
        set(&ui, "nav-items", list(sidebar_items(&apps, &names)));
        set(&ui, "story-rows", list(sidebar_story_rows(&apps, &names)));
        Value::default()
    }) {
        panic!("gallery callback section-toggled: {e}");
    }
    set(&ui, "builtin-count", number(registry::STORIES.len()));
    set(&ui, "story-count", number(options.story_count()));
    let (pages, story_api) = api_pages();
    set(&ui, "api-pages", list(pages));
    set(&ui, "story-api", list(story_api));
    // The Coverage page: the table is drawn from the design data's `coverage` list and filtered here, like the web gallery's.
    set(&ui, "coverage-story", Value::Number(coverage_story()));
    set(&ui, "coverage-columns", list(coverage_columns()));
    set(&ui, "coverage-summary", list(coverage_summary()));
    set(&ui, "coverage-filters", list(coverage_filters()));
    let (rows, shown) = coverage_rows("all", "");
    set(&ui, "coverage-rows", list(rows));
    set(&ui, "coverage-shown", number(shown));
    let weak = ui.as_weak();
    if let Err(e) = ui.set_callback("coverage-changed", move |args| {
        let Some(ui) = weak.upgrade() else {
            return Value::default();
        };
        let arg = |at: usize| args.get(at).cloned().and_then(text_of).unwrap_or_default();
        let (rows, shown) = coverage_rows(&arg(0), &arg(1));
        set(&ui, "coverage-rows", list(rows));
        set(&ui, "coverage-shown", number(shown));
        Value::default()
    }) {
        panic!("gallery callback coverage-changed: {e}");
    }
    // The List and Table stories (P0.17 batch 5) show 10,000 generated rows each.
    set(&ui, "list-rows", list(list_rows(GALLERY_ROWS)));
    set(&ui, "table-columns", list(table_columns()));
    set(&ui, "table-rows", list(table_rows(GALLERY_ROWS)));
    // The Shell story's rail, badges and sidebar come from the sample data (`sample`), with the command palette.
    nav::wire_palette(&ui);
    nav::wire_shell(&ui, options.selection.variant);
    set(&ui, "story", number(options.selection.story));
    set(&ui, "variant", number(options.selection.variant));
    set(&ui, "locale-index", number(usize::from(options.portuguese)));
    set(
        &ui,
        "viewport",
        Value::Number(options.viewport.index().into()),
    );
    set(&ui, "scale-index", number(scale_index(options.scale)));
    set_reduced_motion(&ui, options.reduced_motion);
    set(&ui, "theme-index", number(theme_index(options.theme)));
    Ok(ui)
}

/// The rows of the List story: `count` generated labels, none selected.
pub fn list_rows(count: usize) -> Vec<Value> {
    table::sample_list_labels(count)
        .into_iter()
        .map(|label| {
            record([
                ("label", Value::String(label.into())),
                ("selected", Value::Bool(false)),
            ])
        })
        .collect()
}

/// The columns of the Table story, from [`table::SAMPLE_COLUMNS`]. All sortable, each 160 px wide. A column's `id` is its
/// lower-case header, and its `field` is the same id.
pub fn table_columns() -> Vec<Value> {
    table::SAMPLE_COLUMNS
        .iter()
        .map(|header| {
            let id = header.to_lowercase();
            record([
                ("id", Value::String(id.clone().into())),
                ("header", Value::String((*header).into())),
                ("field", Value::String(id.into())),
                ("width", Value::Number(160.0)),
                ("sortable", Value::Bool(true)),
            ])
        })
        .collect()
}

/// The rows of the Table story: `count` generated rows from [`table::sample_rows`], none selected. A row's `id` is its
/// first cell (the generated name, unique per row).
pub fn table_rows(count: usize) -> Vec<Value> {
    table::sample_rows(count)
        .into_iter()
        .map(|cells| {
            let id = cells[0].clone();
            let cells = cells
                .into_iter()
                .map(|cell| Value::String(cell.into()))
                .collect();
            record([
                ("id", Value::String(id.into())),
                ("cells", list(cells)),
                ("disabled", Value::Bool(false)),
                ("icon", Value::String("".into())),
                ("depth", Value::Number(0.0)),
                ("expandable", Value::Bool(false)),
                ("expanded", Value::Bool(false)),
                ("drop-target", Value::Bool(false)),
            ])
        })
        .collect()
}

/// One sidebar row per heading, and one per story. An empty section gets a note row, not a story. The app's stories
/// follow the built-in sections under one heading, [`registry::APP_LABEL`].
/// The API pages of the design crate (`rimelight_design::API_JSON`) as Slint values, and for every registry story the index
/// of its page (a library component's story shows its page under the story; `-1` for the rest).
pub fn api_pages() -> (Vec<Value>, Vec<Value>) {
    let text = |value: &serde_json::Value, key: &str| {
        Value::String(value[key].as_str().unwrap_or_default().into())
    };
    let rows = |value: &serde_json::Value, key: &str| {
        list(
            value[key]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|row| {
                    record([
                        ("name", text(row, "name")),
                        ("note", text(row, "note")),
                        ("kind", text(row, "type")),
                        ("fallback", text(row, "default")),
                        ("text", text(row, "description")),
                    ])
                })
                .collect(),
        )
    };
    let strings = |value: &serde_json::Value, key: &str| {
        list(
            value[key]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|s| Value::String(s.as_str().unwrap_or_default().into()))
                .collect(),
        )
    };
    // The theme's rows as API rows: `name` and `text` are keys of the row, `kind` one more (none for the base classes).
    let theme_rows =
        |value: &serde_json::Value, key: &str, name: &str, kind: Option<&str>, text_key: &str| {
            list(
                value[key]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|row| {
                        record([
                            ("name", text(row, name)),
                            ("note", Value::String("".into())),
                            (
                                "kind",
                                kind.map_or(Value::String("".into()), |k| text(row, k)),
                            ),
                            ("fallback", Value::String("".into())),
                            ("text", text(row, text_key)),
                        ])
                    })
                    .collect(),
            )
        };
    let json: serde_json::Value =
        serde_json::from_str(rimelight_design::API_JSON).expect("api.json is valid JSON");
    // A page's theme: the slots, the base classes, each variant's values, the compound variants and the defaults.
    let theme_page = |page: &serde_json::Value| {
        let theme = &page["theme"];
        let variants = theme["variants"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|variant| {
                record([
                    ("name", text(variant, "name")),
                    (
                        "values",
                        theme_rows(variant, "values", "value", Some("slot"), "classes"),
                    ),
                ])
            })
            .collect();
        record([
            ("slots", strings(theme, "slots")),
            ("base", theme_rows(theme, "base", "slot", None, "classes")),
            ("variants", list(variants)),
            (
                "compound",
                theme_rows(theme, "compound", "when", Some("slot"), "classes"),
            ),
            (
                "defaults",
                theme_rows(theme, "defaults", "name", None, "value"),
            ),
        ])
    };
    let pages = json["pages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let values = pages
        .iter()
        .map(|page| {
            record([
                ("name", text(page, "name")),
                ("description", text(page, "description")),
                ("props", rows(page, "props")),
                ("slots", rows(page, "slots")),
                ("events", rows(page, "events")),
                ("controlled", strings(page, "controlled")),
                ("parts", strings(page, "parts")),
                ("tsx", text(page, "tsx")),
                ("slintcode", text(page, "slintCode")),
                ("theme", theme_page(page)),
            ])
        })
        .collect();
    let story_api = registry::STORIES
        .iter()
        .map(|story| {
            let index = pages
                .iter()
                .position(|page| page["id"].as_str() == Some(story.id))
                .map_or(-1.0, |i| i as f64);
            Value::Number(index)
        })
        .collect();
    (values, story_api)
}

/// The route of the Coverage page.
const COVERAGE_ID: &str = "overview/coverage";

/// The registry index of the Coverage page.
fn coverage_story() -> f64 {
    registry::STORIES
        .iter()
        .position(|story| story.id == COVERAGE_ID)
        .map_or(-1.0, |i| i as f64)
}

/// The `coverage` object of the design data (`generated/api.json`): the columns, the marks, the filters, the summary
/// cards and the rows (sorted by name). The web gallery draws the same object, so the two tables cannot differ.
fn coverage_data() -> serde_json::Value {
    let json: serde_json::Value =
        serde_json::from_str(rimelight_design::API_JSON).expect("api.json is valid JSON");
    json["coverage"].clone()
}

/// The text of a key of a JSON object.
fn json_text<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

/// The mark columns of the table, after Component and Category: their labels.
pub fn coverage_columns() -> Vec<Value> {
    coverage_data()["columns"]
        .as_array()
        .map(|columns| {
            columns
                .iter()
                .map(|column| Value::String(json_text(column, "label").into()))
                .collect()
        })
        .unwrap_or_default()
}

/// The items of the filter select.
pub fn coverage_filters() -> Vec<Value> {
    coverage_data()["filters"]
        .as_array()
        .map(|filters| {
            filters
                .iter()
                .map(|filter| {
                    record([
                        ("value", Value::String(json_text(filter, "id").into())),
                        ("label", Value::String(json_text(filter, "label").into())),
                        ("disabled", Value::Bool(false)),
                        ("group", Value::String("".into())),
                    ])
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The summary cards above the table.
pub fn coverage_summary() -> Vec<Value> {
    coverage_data()["cards"]
        .as_array()
        .map(|cards| {
            cards
                .iter()
                .map(|card| {
                    record([
                        ("label", Value::String(json_text(card, "label").into())),
                        (
                            "value",
                            number(card["value"].as_u64().unwrap_or_default() as usize),
                        ),
                    ])
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a row shows under a filter: `all` shows every row, another filter the rows with a cross in its group of columns.
fn coverage_matches(data: &serde_json::Value, row: &serde_json::Value, filter: &str) -> bool {
    let group = data["filters"]
        .as_array()
        .and_then(|filters| filters.iter().find(|f| json_text(f, "id") == filter))
        .map_or("", |f| json_text(f, "group"));
    group.is_empty()
        || row["missing"]
            .as_array()
            .is_some_and(|missing| missing.iter().any(|g| g.as_str() == Some(group)))
}

/// The table rows for a filter and a search query, and how many there are. The filter and the search match the web
/// gallery's: the name (any case) or the category contains the query.
pub fn coverage_rows(filter: &str, query: &str) -> (Vec<Value>, usize) {
    let query = query.trim().to_lowercase();
    let data = coverage_data();
    let marks = &data["marks"];
    let rows: Vec<Value> = data["rows"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter(|row| {
            coverage_matches(&data, row, filter)
                && (query.is_empty()
                    || json_text(row, "name").to_lowercase().contains(&query)
                    || json_text(row, "category").contains(&query))
        })
        .map(|row| {
            // A check for a present cell, a cross for a missing one, empty for one that does not apply.
            let cells: Vec<Value> = row["cells"]
                .as_array()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|cell| {
                            Value::String(
                                json_text(marks, cell.as_str().unwrap_or_default()).into(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let story = row["id"]
                .as_str()
                .and_then(|id| registry::STORIES.iter().position(|story| story.id == id))
                .map_or(-1.0, |i| i as f64);
            record([
                ("name", Value::String(json_text(row, "name").into())),
                ("category", Value::String(json_text(row, "category").into())),
                ("marks", list(cells)),
                ("story", Value::Number(story)),
            ])
        })
        .collect();
    let shown = rows.len();
    (rows, shown)
}

pub fn sidebar_rows(apps: &[AppStory], collapsed: &[String]) -> Vec<Value> {
    let row = |title: &str, header: bool, story: i32| {
        record([
            ("title", Value::String(title.into())),
            ("header", Value::Bool(header)),
            ("story", Value::Number(story.into())),
        ])
    };
    let mut rows = Vec::new();
    for section in Section::ALL {
        rows.push(row(section.label(), true, -1));
        if collapsed.iter().any(|name| name == section.label()) {
            continue;
        }
        let stories = registry::stories_in(section);
        if stories.is_empty() {
            rows.push(row("Not ported yet", false, -1));
        }
        for index in stories {
            rows.push(row(registry::STORIES[index].title, false, index as i32));
        }
    }
    if !apps.is_empty() {
        rows.push(row(registry::APP_LABEL, true, -1));
        for (offset, app) in apps.iter().enumerate() {
            let story = registry::STORIES.len() + offset;
            rows.push(row(app.title.as_str(), false, story as i32));
        }
    }
    rows
}

/// The library Sidebar's items, one per row of [`sidebar_rows`]: a section heading is a `heading` (expanded), a story or
/// note row a `page`. Built from the same rows, so item `i` and row `i` are the same entry.
pub fn sidebar_items(apps: &[AppStory], collapsed: &[String]) -> Vec<Value> {
    sidebar_rows(apps, collapsed)
        .iter()
        .map(|row| {
            let header = flag(field(row, "header"));
            record([
                ("label", field(row, "title")),
                ("icon", Value::String("".into())),
                ("badge", Value::String("".into())),
                ("active", Value::Bool(false)),
                (
                    "open",
                    Value::Bool(header && !flag_collapsed(row, collapsed)),
                ),
                (
                    "kind",
                    enumeration("SidebarItemKind", if header { "heading" } else { "page" }),
                ),
                ("depth", Value::Number(1.0)),
                ("count", Value::Number(0.0)),
                ("status", enumeration("SidebarItemStatus", "none")),
                ("bold", Value::Bool(false)),
                ("leading", enumeration("SidebarItemLeading", "none")),
                ("image", Value::Image(slint::Image::default())),
                ("initials", Value::String("".into())),
                ("private", Value::Bool(false)),
                ("people", Value::Number(0.0)),
            ])
        })
        .collect()
}

/// The text of a string value.
fn text_of(value: Value) -> Option<String> {
    slint::SharedString::try_from(value)
        .ok()
        .map(|s| s.to_string())
}

/// Whether a heading row names a collapsed section.
fn flag_collapsed(row: &Value, collapsed: &[String]) -> bool {
    text_of(field(row, "title")).is_some_and(|title| collapsed.contains(&title))
}

/// Per story (index = story), the index of its row in [`sidebar_rows`], or -1 when it has none. The gallery's highlight
/// follows the story through it.
pub fn sidebar_story_rows(apps: &[AppStory], collapsed: &[String]) -> Vec<Value> {
    let rows = sidebar_rows(apps, collapsed);
    let mut row_of = vec![-1.0; registry::STORIES.len() + apps.len()];
    for (index, row) in rows.iter().enumerate() {
        let story = f64::try_from(field(row, "story")).unwrap_or(-1.0);
        if let Some(slot) = usize::try_from(story as i64)
            .ok()
            .and_then(|story| row_of.get_mut(story))
        {
            *slot = index as f64;
        }
    }
    row_of.into_iter().map(Value::Number).collect()
}

fn theme_index(mode: Mode) -> usize {
    match mode {
        Mode::Light => 0,
        Mode::Dark => 1,
        Mode::System => 2,
    }
}

fn scale_index(scale: TextScale) -> usize {
    match scale {
        TextScale::P100 => 0,
        TextScale::P125 => 1,
        TextScale::P150 => 2,
        TextScale::P200 => 3,
    }
}

fn set_tokens(ui: &ComponentInstance, name: &str, value: Value) {
    if let Err(e) = ui.set_global_property("Tokens", name, value) {
        panic!("Tokens.{name}: {e}");
    }
}

/// Sets light, dark or system on the `Tokens` global.
pub fn set_mode(ui: &ComponentInstance, mode: Mode) {
    let choice = match mode {
        Mode::Light => "light",
        Mode::Dark => "dark",
        Mode::System => "system",
    };
    set_tokens(
        ui,
        "theme",
        Value::EnumerationValue("ThemeChoice".into(), choice.into()),
    );
}

/// The text scale (100, 125, 150 or 200 per cent).
pub fn set_text_scale(ui: &ComponentInstance, scale: TextScale) {
    set_tokens(ui, "text-scale-percent", number(scale.percent() as usize));
}

/// The manual reduced-motion flag.
pub fn set_reduced_motion(ui: &ComponentInstance, on: bool) {
    set_tokens(ui, "reduced-motion", Value::Bool(on));
}

/// Whether the tokens currently resolve to the dark set.
pub fn is_dark(ui: &ComponentInstance) -> bool {
    ui.get_global_property("Tokens", "dark")
        .ok()
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

/// Runs the action of the selected variant, if it has one. Called once the window is shown. App variants have none.
pub fn run_after_render(ui: &ComponentInstance, options: &Options) {
    if options.foundations {
        return;
    }
    let invoke = |name: &str| {
        if let Err(e) = ui.invoke(name, &[]) {
            panic!("gallery callback {name}: {e}");
        }
    };
    match registry::after_render(options.selection) {
        AfterRender::None => {}
        AfterRender::FocusFirstChip => invoke("focus-first"),
        AfterRender::FocusSidebar => invoke("focus-sidebar"),
        AfterRender::OpenPopover => {
            // A first render lays the window out, so the popup is placed from the trigger's real position.
            let _ = ui.window().take_snapshot();
            invoke("open-popover");
            // Overlays that open through `changed` handlers (open → show) settle over render passes; one per link.
            for _ in 0..3 {
                let _ = ui.window().take_snapshot();
            }
        }
    }
    // The forced states named by the story data. A first render lays the window out so the nodes have their positions.
    {
        let _ = ui.window().take_snapshot();
        apply_forced_states(ui);
    }
}

/// Applies the forced states of the story (parity plan 5.5): the story data names a node as hovered or focused, and the
/// generated markup gives that node the id `forced-<state>-<n>`. A hover moves the pointer to the node's centre, an active
/// state presses there, and a focus sends one Tab for each enabled control before it, and one more. Only one
/// pointer state can hold at a time, so the last node wins. Needs the Slint debug info for the ids.
pub fn apply_forced_states(ui: &ComponentInstance) {
    use i_slint_backend_testing::ElementRoot as _;
    use slint::platform::{PointerEventButton, WindowEvent};
    use std::ops::ControlFlow;

    // The number of enabled controls the keyboard reaches before each node, in tree order: a focus is that many Tabs and one.
    let mut before = 0usize;
    let mut forced: Vec<(String, f32, f32, usize)> = Vec::new();
    ui.root_element().visit_descendants(|element| {
        let marker = element.id().and_then(|id| {
            id.as_str()
                .split_once("::")
                .filter(|(_, local)| local.starts_with("forced-"))
                .map(|(_, local)| local.to_string())
        });
        if let Some(local) = marker {
            let position = element.absolute_position();
            let size = element.size();
            forced.push((
                local,
                position.x + size.width / 2.0,
                position.y + size.height / 2.0,
                before,
            ));
        } else if element.accessible_enabled().unwrap_or(false)
            && element.accessible_role().is_some_and(|role| {
                use i_slint_backend_testing::AccessibleRole as Role;
                matches!(
                    role,
                    Role::Button
                        | Role::Checkbox
                        | Role::Switch
                        | Role::RadioButton
                        | Role::Slider
                        | Role::Spinbox
                        | Role::Combobox
                        | Role::TextInput
                        | Role::Tab
                )
            })
        {
            before += 1;
        }
        ControlFlow::<()>::Continue(())
    });
    for (local, x, y, tabs_before) in forced {
        let at = slint::LogicalPosition::new(x, y);
        let window = ui.window();
        match local.split('-').nth(1).unwrap_or("") {
            "hover" => window.dispatch_event(WindowEvent::PointerMoved { position: at }),
            "active" => {
                window.dispatch_event(WindowEvent::PointerMoved { position: at });
                window.dispatch_event(WindowEvent::PointerPressed {
                    position: at,
                    button: PointerEventButton::Left,
                });
            }
            "focus" => {
                for _ in 0..=tabs_before {
                    window.dispatch_event(WindowEvent::KeyPressed { text: "	".into() });
                    window.dispatch_event(WindowEvent::KeyReleased { text: "	".into() });
                }
            }
            _ => {}
        }
        // One render settles the state before the next node or the snapshot.
        let _ = window.take_snapshot();
    }
}

/// The options the window shows now: its current story, variant and toolbar choices, read back from the window. The app
/// folder and stories are kept from `previous`; a reload uses it.
pub fn current_options(ui: &ComponentInstance, previous: &Options) -> Options {
    if previous.foundations {
        return previous.clone();
    }
    let theme = match get_int(ui, "theme-index") {
        0 => Mode::Light,
        1 => Mode::Dark,
        _ => Mode::System,
    };
    let scale = match get_int(ui, "scale-index") {
        1 => TextScale::P125,
        2 => TextScale::P150,
        3 => TextScale::P200,
        _ => TextScale::P100,
    };
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    Options {
        foundations: false,
        selection: Selection {
            story: get_int(ui, "story").max(0) as usize,
            variant: get_int(ui, "variant").max(0) as usize,
        },
        theme,
        portuguese: get_int(ui, "locale-index") == 1,
        viewport: Viewport::from_index(get_int(ui, "viewport")),
        scale,
        reduced_motion: ui
            .get_global_property("Tokens", "reduced-motion")
            .ok()
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false),
        size: (size.width as u32, size.height as u32),
        app_dir: previous.app_dir.clone(),
        apps: previous.apps.clone(),
    }
    .checked()
}

/// The newest modification time of any file under `dir`.
fn newest_change(dir: &Path) -> SystemTime {
    let mut newest = SystemTime::UNIX_EPOCH;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return newest;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let time = if path.is_dir() {
            newest_change(&path)
        } else {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH)
        };
        newest = newest.max(time);
    }
    newest
}

/// The newest change under `ui/` and, when there is an app folder, under that folder.
fn newest_change_in(options: &Options) -> SystemTime {
    let mut newest = newest_change(Path::new(UI_DIR));
    if let Some(dir) = &options.app_dir {
        newest = newest.max(newest_change(dir));
    }
    newest
}

/// Opens the window and runs its event loop until it closes. Every half second it checks `ui/` (and the app folder) for a
/// change; on one it recompiles, reloads the app's stories, swaps in a new window with the same story and toolbar choices,
/// and closes the old one. A markup error is printed and the old window stays.
pub fn run(options: &Options) -> Result<(), String> {
    let compiled = compile(options.app_dir.as_deref())?;
    let ui = build(&compiled, options)?;
    ui.show().map_err(|e| format!("show failed: {e}"))?;
    run_after_render(&ui, options);

    let current = Rc::new(RefCell::new(ui));
    let seen = Rc::new(RefCell::new(newest_change_in(options)));
    let base = options.clone();
    let timer = slint::Timer::default();
    let watched = current.clone();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(500),
        move || {
            let now = newest_change_in(&base);
            if now <= *seen.borrow() {
                return;
            }
            *seen.borrow_mut() = now;
            let started = std::time::Instant::now();
            let mut options = current_options(&watched.borrow(), &base);
            if let Some(dir) = options.app_dir.clone() {
                match registry::load_app_stories(&dir) {
                    Ok(apps) => {
                        options.apps = apps;
                        options = options.checked();
                    }
                    Err(message) => {
                        eprintln!(
                            "rimelight_gallery: reload failed, keeping the old window:\n{message}"
                        );
                        return;
                    }
                }
            }
            let fresh =
                compile(options.app_dir.as_deref()).and_then(|compiled| build(&compiled, &options));
            match fresh {
                Ok(next) => {
                    if let Err(e) = next.show() {
                        eprintln!("rimelight_gallery: reload show failed: {e}");
                        return;
                    }
                    run_after_render(&next, &options);
                    let old = std::mem::replace(&mut *watched.borrow_mut(), next);
                    let _ = old.hide();
                    eprintln!("rimelight_gallery: reloaded in {:?}", started.elapsed());
                }
                Err(message) => eprintln!(
                    "rimelight_gallery: reload failed, keeping the old window:\n{message}"
                ),
            }
        },
    );
    slint::run_event_loop().map_err(|e| format!("run failed: {e}"))?;
    drop(timer);
    Ok(())
}

/// Installs the headless platform: Slint's testing backend with the software renderer. No native window is ever
/// created in this process, so a capture shows nothing on the desktop. Call once per thread, before any window is built.
pub fn install_headless() -> Result<(), String> {
    use i_slint_backend_testing::testing_backend::{TestingBackend, TestingBackendOptions};
    let backend = TestingBackend::new(TestingBackendOptions {
        mock_time: true,
        threading: false,
        renderer_name: Some("software".into()),
    });
    slint::platform::set_platform(Box::new(backend))
        .map_err(|e| format!("could not install the headless platform: {e}"))
}

/// The number of distinct colours in a rendered frame; the render test uses it to refuse a blank frame.
#[cfg(test)]
fn distinct_colours(pixels: &[[u8; 4]]) -> usize {
    pixels
        .iter()
        .copied()
        .collect::<std::collections::HashSet<[u8; 4]>>()
        .len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;
    use slint::platform::{Key, WindowEvent};
    use slint::{Model as _, SharedString};

    #[test]
    fn every_component_route_has_an_api_page() {
        let (pages, story_api) = api_pages();
        assert_eq!(story_api.len(), registry::STORIES.len());
        let mut with_page = 0;
        for (story, index) in registry::STORIES.iter().zip(&story_api) {
            let has = f64::try_from(index.clone()).unwrap_or(-1.0) >= 0.0;
            if story.id.starts_with("components/") {
                assert!(has, "{} has no API page", story.id);
                with_page += 1;
            } else {
                assert!(!has, "{} is not a component but has an API page", story.id);
            }
        }
        assert_eq!(with_page, pages.len());
    }

    #[test]
    fn blank_frames_have_one_colour() {
        let flat = [[1u8, 2, 3, 255]; 100];
        assert_eq!(distinct_colours(&flat), 1);
    }

    #[test]
    fn viewports_parse_and_index() {
        assert_eq!(Viewport::parse("phone"), Some(Viewport::Phone));
        assert_eq!(Viewport::parse("watch"), None);
        assert_eq!(Viewport::Tablet.index(), 1);
        assert_eq!(Viewport::from_index(2), Viewport::Phone);
    }

    #[test]
    fn every_section_has_a_row_and_each_story_one() {
        let rows = sidebar_rows(&[], &[]);
        let field = |row: &Value, name: &str| match row {
            Value::Struct(s) => s.get_field(name).cloned().unwrap_or_default(),
            _ => Value::Void,
        };
        let headers = rows
            .iter()
            .filter(|r| field(r, "header") == Value::Bool(true))
            .count();
        assert_eq!(headers, Section::ALL.len());
        let stories = rows
            .iter()
            .filter(|r| f64::try_from(field(r, "story")).unwrap_or(-1.0) >= 0.0)
            .count();
        assert_eq!(stories, registry::STORIES.len());
    }

    fn press(ui: &ComponentInstance, key: Key) {
        let text: SharedString = key.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    /// S2 gallery interaction test on the interpreter. Real key events: Up and Down move the sidebar selection, Tab moves
    /// between toolbar chips, and Space chooses one. One test function, because the testing backend is installed once
    /// per thread. The app-stories check runs at the end, on the same backend.
    #[test]
    fn gallery_compiles_builds_every_story_and_follows_the_keys() {
        install_headless().expect("install the testing backend");
        let compiled = compile(None).expect("ui/dev.slint compiles");

        // The foundations sheet builds and renders.
        let foundations = Options {
            foundations: true,
            ..Options::default()
        };
        let sheet = build(&compiled, &foundations).expect("build the foundations sheet");
        sheet.show().expect("show the foundations sheet");
        let buffer = sheet.window().take_snapshot().expect("snapshot");
        let (pixels, _) = buffer.as_bytes().as_chunks::<4>();
        assert!(distinct_colours(pixels) >= MIN_DISTINCT_COLOURS);

        // The story list is a scroll area under the sidebar title. At 1280x800 its visible height must stay tall, so every
        // section is reachable. A collapsed list (about one row, as in the P0.17 regression) fails this.
        let ui = build(&compiled, &Options::default()).expect("build the gallery");
        ui.show().expect("show the gallery");
        let height = f64::try_from(get(&ui, "story-list-height")).unwrap_or_default();
        assert!(
            height > 300.0,
            "story list visible height is {height} px at 1280x800"
        );

        // Every registered story builds and shows its own index in the window.
        for line in registry::listing(&[]) {
            let selection = registry::resolve(&line, &[]).expect("listing ids resolve");
            let options = Options {
                selection,
                ..Options::default()
            };
            let ui = build(&compiled, &options).expect("build the gallery");
            ui.show().expect("show the gallery");
            assert_eq!(get_int(&ui, "story"), selection.story as i32, "{line}");
            assert_eq!(get_int(&ui, "variant"), selection.variant as i32, "{line}");
            // A shown window stays in memory until it is hidden, and there is one for every variant of every story.
            ui.hide().expect("hide the gallery");
        }

        // The sidebar: Up and Down change the story, and stop at the ends.
        assert_eq!(get_int(&ui, "story-count"), registry::STORIES.len() as i32);
        assert_eq!(
            get_int(&ui, "builtin-count"),
            registry::STORIES.len() as i32
        );
        ui.invoke("focus-sidebar", &[]).expect("focus-sidebar");
        press(&ui, Key::DownArrow);
        assert_eq!(get_int(&ui, "story"), 1, "Down selects the next story");
        press(&ui, Key::DownArrow);
        assert_eq!(get_int(&ui, "story"), 2);
        press(&ui, Key::UpArrow);
        assert_eq!(get_int(&ui, "story"), 1, "Up selects the previous story");
        for _ in 0..20 {
            press(&ui, Key::UpArrow);
        }
        assert_eq!(get_int(&ui, "story"), 0, "Up stops at the first story");
        for _ in 0..registry::STORIES.len() {
            press(&ui, Key::DownArrow);
        }
        assert_eq!(
            get_int(&ui, "story"),
            registry::STORIES.len() as i32 - 1,
            "Down stops at the last story"
        );

        // The rows: one heading per section, and each story once.
        let Value::Model(rows) = get(&ui, "rows") else {
            panic!("rows is a model")
        };
        assert_eq!(rows.row_count(), sidebar_rows(&[], &[]).len());

        // The toolbar: the focus action gives the theme Select focus, and the choices write the window state.
        set(&ui, "story", number(0));
        ui.invoke("focus-first", &[]).expect("focus-first");
        ui.invoke("set-theme", &[number(1)]).expect("set-theme");
        assert_eq!(get_int(&ui, "theme-index"), 1);
        assert!(is_dark(&ui));
        ui.invoke("set-scale", &[number(2)]).expect("set-scale");
        assert_eq!(get_int(&ui, "scale-index"), 2);

        // The Select and Menu rules answer through the interpreter (a wired global returns more than its default).
        let options = list(vec![
            nav::select_option_value("a", "Alpha", false),
            nav::select_option_value("b", "Beta", true),
            nav::select_option_value("c", "Gamma", false),
        ]);
        let next = ui
            .invoke_global(
                "SelectNav",
                "next-enabled",
                &[options, Value::Number(0.0), Value::Number(1.0)],
            )
            .expect("SelectNav.next-enabled");
        assert_eq!(next, Value::Number(2.0), "the disabled Beta is skipped");

        // The shell story: the rail is filled from the sample areas and a rail pick changes the area.
        let Value::Model(rail) = get(&ui, "shell-rail") else {
            panic!("shell-rail is a model")
        };
        assert_eq!(rail.row_count(), sample::areas().len());
        ui.invoke("shell-area-picked", &[Value::Number(1.0)])
            .expect("shell-area-picked");
        assert_eq!(get_int(&ui, "shell-area"), 1);

        app_stories_build_after_the_built_ins();
    }

    /// The app stories path: a temp folder with `stories.slint` (an `AppStories` that shows its story and variant)
    /// and `stories.txt` with one story. The window builds, counts the app story after the built-ins, and draws it.
    /// Called from the one test that installs the backend, so the folder is removed on every path.
    fn app_stories_build_after_the_built_ins() {
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!(
            "rimelight_gallery_app_stories_{}",
            std::process::id()
        ));
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(&dir).expect("create the app folder");
        const APP_MARKUP: &str = r#"export component AppStories inherits Rectangle {
    in property <int> story;
    in property <int> variant;
    in property <bool> pt;
    Text { text: "App story " + story + " variant " + variant; }
}
"#;
        std::fs::write(dir.join("stories.slint"), APP_MARKUP).expect("write stories.slint");
        std::fs::write(
            dir.join("stories.txt"),
            "# one app story\nshell/app-note|App note|detail\n",
        )
        .expect("write stories.txt");

        let apps = registry::load_app_stories(&dir).expect("stories.txt parses");
        let story = registry::STORIES.len();
        let options = Options {
            app_dir: Some(dir.clone()),
            apps,
            selection: Selection { story, variant: 1 },
            ..Options::default()
        };
        let compiled = compile(options.app_dir.as_deref()).expect("compile with the app stories");
        let ui = build(&compiled, &options).expect("build GalleryWindow with app stories");
        ui.show().expect("show GalleryWindow with app stories");
        run_after_render(&ui, &options);

        assert_eq!(
            get_int(&ui, "builtin-count"),
            registry::STORIES.len() as i32
        );
        assert_eq!(
            get_int(&ui, "story-count"),
            (registry::STORIES.len() + 1) as i32
        );
        assert_eq!(get_int(&ui, "story"), story as i32);
        assert_eq!(get_int(&ui, "variant"), 1);
        let buffer = ui.window().take_snapshot().expect("snapshot");
        let (pixels, _) = buffer.as_bytes().as_chunks::<4>();
        assert!(distinct_colours(pixels) >= MIN_DISTINCT_COLOURS);

        // The listing and the sidebar know the app story, and it resolves to its index.
        assert!(registry::listing(&options.apps).contains(&"shell/app-note#detail".to_string()));
        assert_eq!(
            registry::resolve("shell/app-note", &options.apps).expect("resolves"),
            Selection { story, variant: 0 }
        );
        assert!(sidebar_rows(&options.apps, &[]).len() > sidebar_rows(&[], &[]).len());
    }
}
