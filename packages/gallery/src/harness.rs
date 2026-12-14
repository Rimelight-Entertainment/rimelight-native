//! The gallery harness on the Slint interpreter (decision 0044). It compiles `ui/dev.slint` at run time and builds the
//! `GalleryWindow` or the `FoundationsWindow` from options. An app's stories come in through the `@app_stories` library
//! path (see [`compile`]). It runs the window with live reload, or captures one frame to a PNG.
//!
//! Capture uses `Window::take_snapshot`, which renders the frame in software through the Slint renderer. A frame whose
//! sampled colours are fewer than [`MIN_DISTINCT_COLOURS`] is refused: it is blank, and a blank capture is a failure,
//! not evidence.

#[cfg(not(target_arch = "wasm32"))]
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::pin;
#[cfg(not(target_arch = "wasm32"))]
use std::rc::Rc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::task::Wake;
use std::task::{Context, Poll, Waker};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, Thread};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, SystemTime};

use rimelight_ui_kit::table;
use rimelight_ui_kit::theme::{Mode, TextScale};
use slint::ComponentHandle as _;
use slint_interpreter::{CompilationResult, Compiler, ComponentInstance, Value};

use crate::nav;
use crate::registry::{self, AfterRender, AppStory, Section, Selection};
use crate::values::{list, number, record};

/// The markup folder of the gallery. The gallery reads it at run time, so a markup edit needs no cargo build.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// The folder `@app_stories` maps to when no app stories are given: an `AppStories` that draws nothing.
const NO_APP_STORIES: &str = "no-app-stories";

/// The library path that maps to an app's story folder: `@app_stories/stories.slint`.
const APP_LIBRARY: &str = "app_stories";

/// A capture with fewer distinct colours than this is refused as blank.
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
    pub chrome: bool,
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
            chrome: true,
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
#[cfg(not(target_arch = "wasm32"))]
pub fn dev_slint() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("slint-project.json")
}

/// Compiles `ui/dev.slint` (through the project file, see [`dev_slint`]), with `@app_stories` mapped to the app's story
/// folder, or to the empty stub `ui/no-app-stories` when there is none. On an error, returns every error diagnostic, one
/// per line.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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

/// The web build's compile. The crate's `slint-project.json` (its `edition` and `experimental-features`) and its `main` come
/// from the bundle, not the file system. Imports resolve through the bundled table (see `build.rs`), and `@app_stories`
/// is the empty stub, since the web gallery has no app folder. The table's paths are virtual, `/<library>/<file>`.
#[cfg(target_arch = "wasm32")]
pub fn compile_bundled() -> Result<CompilationResult, String> {
    use std::io;
    use std::pin::Pin;

    let project_text = bundled_text("gallery/slint-project.json")
        .ok_or("the bundle has no gallery/slint-project.json")?;
    let project: serde_json::Value =
        serde_json::from_str(project_text).map_err(|e| format!("slint-project.json: {e}"))?;
    let edition = project
        .get("edition")
        .and_then(serde_json::Value::as_str)
        .ok_or("slint-project.json has no edition")?;
    let (major, minor): (u32, u32) = edition
        .split_once('.')
        .and_then(|(major, minor)| Some((major.parse().ok()?, minor.parse().ok()?)))
        .ok_or_else(|| format!("slint-project.json: edition {edition:?} is not major.minor"))?;
    let main = project
        .get("main")
        .and_then(serde_json::Value::as_str)
        .ok_or("slint-project.json has no main")?;
    let main_key = format!("gallery/{main}");
    let main_source =
        bundled_text(&main_key).ok_or_else(|| format!("the bundle has no {main_key}"))?;

    let mut compiler = Compiler::default();
    compiler.set_edition((major, minor));
    // The features are the project file's list, as the interpreter reads it from disk in the native build.
    let features = project
        .get("experimental-features")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    compiler
        .compiler_configuration(i_slint_core::InternalToken)
        .experimental_features = serde_json::from_value(features)
        .map_err(|e| format!("slint-project.json: experimental-features: {e}"))?;
    compiler.set_library_paths(bundled_library_paths());
    type Loaded = Pin<Box<dyn Future<Output = Option<io::Result<String>>>>>;
    compiler.set_file_loader(|path: &Path| -> Loaded {
        // A bundled file is ready at once; anything else is not in the bundle, so the compiler reports it as missing.
        let key = path.to_string_lossy();
        let text: Option<io::Result<String>> =
            bundled_text(key.trim_start_matches('/')).map(|text| Ok(text.to_string()));
        Box::pin(std::future::ready(text))
    });
    let result = block_on(compiler.build_from_source(
        main_source.to_string(),
        PathBuf::from(format!("/{main_key}")),
    ));
    check_errors(result)
}

/// The text of a bundled file, by its virtual path without the leading slash (`gallery/ui/dev.slint`).
#[cfg(target_arch = "wasm32")]
fn bundled_text(key: &str) -> Option<&'static str> {
    crate::bundled::EMBEDDED_SLINT
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, text)| *text)
}

/// The library paths of the web build: the same four names as [`library_paths`], as virtual roots of the bundle.
#[cfg(target_arch = "wasm32")]
fn bundled_library_paths() -> HashMap<String, PathBuf> {
    HashMap::from([
        (
            "rimelight_design".to_string(),
            PathBuf::from("/rimelight_design"),
        ),
        ("rimelight_ui".to_string(), PathBuf::from("/rimelight_ui")),
        (
            "rimelight_shell".to_string(),
            PathBuf::from("/rimelight_shell"),
        ),
        (
            APP_LIBRARY.to_string(),
            PathBuf::from(format!("/gallery/ui/{NO_APP_STORIES}")),
        ),
    ])
}

/// The library paths every compile uses.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
struct ThreadWaker(Thread);

#[cfg(not(target_arch = "wasm32"))]
impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future to completion on the current thread. The compile future only needs the thread to park between polls.
#[cfg(not(target_arch = "wasm32"))]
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

/// On the web there is no thread to park, and the bundled compile never waits (its file loader is ready at once), so one
/// poll with a no-op waker finishes it.
#[cfg(target_arch = "wasm32")]
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = pin!(future);
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("the bundled gallery compile must finish without waiting"),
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
    nav::wire_ui(&ui, frame_width);
    nav::wire_ui_strings(&ui, options.portuguese);
    if options.foundations {
        set(&ui, "pt", Value::Bool(options.portuguese));
        return Ok(ui);
    }

    // Every window that shows a Select or a Menu wires their search callbacks (S6, S7), and a ColorPicker its hex parser.
    nav::wire_select(&ui);
    nav::wire_menu(&ui);
    nav::wire_colour(&ui);
    set(&ui, "rows", list(sidebar_rows(&options.apps)));
    set(&ui, "builtin-count", number(registry::STORIES.len()));
    set(&ui, "story-count", number(options.story_count()));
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
    set(&ui, "chrome", Value::Bool(options.chrome));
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

/// The columns of the Table story, from [`table::SAMPLE_COLUMNS`]. All sortable, each 160 px wide.
pub fn table_columns() -> Vec<Value> {
    table::SAMPLE_COLUMNS
        .iter()
        .map(|title| {
            record([
                ("title", Value::String((*title).into())),
                ("width", Value::Number(160.0)),
                ("sortable", Value::Bool(true)),
            ])
        })
        .collect()
}

/// The rows of the Table story: `count` generated rows from [`table::sample_rows`], none selected.
pub fn table_rows(count: usize) -> Vec<Value> {
    table::sample_rows(count)
        .into_iter()
        .map(|cells| {
            let cells = cells
                .into_iter()
                .map(|cell| Value::String(cell.into()))
                .collect();
            record([("cells", list(cells)), ("selected", Value::Bool(false))])
        })
        .collect()
}

/// One sidebar row per heading, and one per story. An empty section gets a note row, not a story. The app's stories
/// follow the built-in sections under one heading, [`registry::APP_LABEL`].
pub fn sidebar_rows(apps: &[AppStory]) -> Vec<Value> {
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
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = ui.window().take_snapshot();
        apply_forced_states(ui);
    }
}

/// Applies the forced states of the story (parity plan 5.5): the story data names a node as hovered or focused, and the
/// generated markup gives that node the id `forced-<state>-<n>`. A hover moves the pointer to the node's centre, an active
/// state presses there, and a focus sends one Tab for each enabled control before it, and one more. Only one
/// pointer state can hold at a time, so the last node wins. Needs the Slint debug info for the ids.
#[cfg(not(target_arch = "wasm32"))]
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
/// folder and stories are kept from `previous`; a reload or the web build's state report uses it.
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
        chrome: bool::try_from(get(ui, "chrome")).unwrap_or(true),
        size: (size.width as u32, size.height as u32),
        app_dir: previous.app_dir.clone(),
        apps: previous.apps.clone(),
    }
    .checked()
}

/// The newest modification time of any file under `dir`.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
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

/// Why a capture failed. `Blank` is the blank-image check, which the binary reports with its own exit code.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub enum CaptureError {
    Blank(String),
    Failed(String),
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::Blank(message) | CaptureError::Failed(message) => f.write_str(message),
        }
    }
}

/// Renders the window headlessly at its size and writes the PNG at `out`. Needs [`install_headless`] first.
#[cfg(not(target_arch = "wasm32"))]
pub fn capture(options: &Options, out: &Path) -> Result<String, CaptureError> {
    let compiled = compile(options.app_dir.as_deref()).map_err(CaptureError::Failed)?;
    let ui = build(&compiled, options).map_err(CaptureError::Failed)?;
    ui.show()
        .map_err(|e| CaptureError::Failed(format!("show failed: {e}")))?;
    run_after_render(&ui, options);
    snapshot_to_png(&ui, out)
}

/// Takes the snapshot, refuses a blank frame, and writes the PNG. Returns a one-line description.
#[cfg(not(target_arch = "wasm32"))]
fn snapshot_to_png(ui: &ComponentInstance, out: &Path) -> Result<String, CaptureError> {
    let failed = CaptureError::Failed;
    let buffer = ui
        .window()
        .take_snapshot()
        .map_err(|e| failed(format!("take_snapshot failed: {e}")))?;
    let bytes = buffer.as_bytes();
    let (pixels, _) = bytes.as_chunks::<4>();
    let distinct = distinct_colours(pixels);
    if distinct < MIN_DISTINCT_COLOURS {
        return Err(CaptureError::Blank(format!(
            "captured image is blank ({distinct} distinct colours, need {MIN_DISTINCT_COLOURS}): {}",
            out.display()
        )));
    }
    let img = image::RgbaImage::from_raw(buffer.width(), buffer.height(), bytes.to_vec())
        .ok_or_else(|| failed("snapshot buffer does not match its size".to_string()))?;
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| failed(format!("cannot create {}: {e}", parent.display())))?;
    }
    img.save(out)
        .map_err(|e| failed(format!("could not write {}: {e}", out.display())))?;
    Ok(format!(
        "snapshot {}x{} dark={} distinct={distinct} -> {}",
        buffer.width(),
        buffer.height(),
        is_dark(ui),
        out.display()
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn distinct_colours(pixels: &[[u8; 4]]) -> usize {
    pixels
        .iter()
        .copied()
        .collect::<std::collections::HashSet<[u8; 4]>>()
        .len()
}

/// The themes of the automated capture: file name part and mode.
#[cfg(not(target_arch = "wasm32"))]
const CAPTURE_THEMES: [(&str, Mode); 2] = [("light", Mode::Light), ("dark", Mode::Dark)];

/// The viewports of the automated capture: file name part, the frame's [`Viewport`] and the window size in logical pixels.
#[cfg(not(target_arch = "wasm32"))]
const CAPTURE_VIEWPORTS: [(&str, Viewport, (u32, u32)); 3] = [
    ("desktop", Viewport::Desktop, (1280, 800)),
    ("tablet", Viewport::Tablet, (834, 1112)),
    ("phone", Viewport::Phone, (390, 844)),
];

/// The environment variable that makes the Slint compiler keep the debug info the element ids need.
#[cfg(not(target_arch = "wasm32"))]
const DEBUG_INFO_VARIABLE: &str = "SLINT_EMIT_DEBUG_INFO";

/// A part's box in logical pixels. [`geometry`] gives it relative to the story card.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Lower-cases a name and drops its `-` and `_`, so Slint's kebab-case names (`leading-icon`) and the spec's camelCase
/// slot names (`leadingIcon`) compare equal.
pub fn normalise(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The theme slot names of a component, from the design data. `component` is a spec name (`Button`), a kebab-case name
/// (`avatar-group`) or the name segment of a story id (`button`); the match ignores case and dashes.
pub fn design_slots(component: &str) -> Option<&'static [&'static str]> {
    let wanted = normalise(component);
    rimelight_design::ui_data::THEMES
        .iter()
        .find(|theme| normalise(theme.name) == wanted)
        .map(|theme| theme.slots)
}

/// The component a story is about: the name segment of its id (`components/button` gives `button`). A story of a
/// component that has no theme (a foundations story, say) gets no parts.
pub fn component_of_story(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// Whether an element id (`Button::leading`, as the Slint testing backend reports it) belongs to `component`, the element's
/// declaring Slint component. Names are compared with [`normalise`].
pub fn is_component_element(element_id: &str, component: &str) -> bool {
    element_id
        .split_once("::")
        .is_some_and(|(owner, _)| normalise(themed_owner(owner)) == normalise(component))
}

/// The themed component an element owner draws parts for. A private helper component named `<Component>Part`
/// (`TooltipPart`) draws parts of `<Component>`, so its element ids count as that component's. Any other owner is itself.
pub fn themed_owner(owner: &str) -> &str {
    owner
        .strip_suffix("Part")
        .filter(|base| design_slots(base).is_some())
        .unwrap_or(owner)
}

/// Whether an element id (`Separator::icon-instance`) marks the stand-in of a nested component's root (see [`geometry`]).
pub fn is_instance_marker(element_id: &str) -> bool {
    element_id.split_once("::").is_some_and(|(_, local)| {
        let local = local
            .rsplit_once('-')
            .filter(|(_, n)| n.chars().all(|c| c.is_ascii_digit()))
            .map_or(local, |(b, _)| b);
        normalise(local).ends_with("instance")
    })
}

/// Whether an element id (`Avatar::root-inner`) names the inner element that is the component's web `root` (see [`geometry`]).
pub fn is_inner_root(element_id: &str) -> bool {
    element_id
        .split_once("::")
        .is_some_and(|(_, local)| normalise(local) == "rootinner")
}

/// The spec part an element id names, or None. `root` is the component's root element, whatever its own name. Any other
/// name must match one of the component's theme `slots` (see [`design_slots`]); the part is the slot's spec name. An id of
/// another component gives None.
pub fn part_name(
    element_id: &str,
    component: &str,
    slots: &[&'static str],
) -> Option<&'static str> {
    if !is_component_element(element_id, component) {
        return None;
    }
    let (_, local) = element_id.split_once("::")?;
    // A component that builds a part in several branches (`if` blocks cannot share an id) numbers the repeats: `border-2`.
    let local = local
        .rsplit_once('-')
        .filter(|(_, n)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        .map_or(local, |(base, _)| base);
    // An element cannot take the id of a Slint slot of its own component (`trigger`): `trigger-part` names the part.
    let local = local.strip_suffix("-part").unwrap_or(local);
    let key = normalise(local);
    if key == "root" {
        return Some("root");
    }
    slots.iter().copied().find(|slot| normalise(slot) == key)
}

/// Captures every story and variant in every theme and viewport (parity plan 5.5, step 1) into `out`. Each capture is a
/// PNG and a JSON file of the parts' boxes, in `<out>/<story id with / as ->/<variant>.<theme>.<viewport>.{png,json}`.
/// Chrome is off. `only` limits the run to one story and variant (`--story`). The run stops at the first failed capture.
/// Needs [`install_headless`] first and the debug info of the Slint compiler (`SLINT_EMIT_DEBUG_INFO=1`). Returns the number
/// of captures written.
#[cfg(not(target_arch = "wasm32"))]
pub fn capture_all(
    base: &Options,
    out: &Path,
    only: Option<Selection>,
) -> Result<usize, CaptureError> {
    if std::env::var_os(DEBUG_INFO_VARIABLE).is_none() {
        return Err(CaptureError::Failed(format!(
            "--capture-all needs the Slint debug info for element ids: run with {DEBUG_INFO_VARIABLE}=1"
        )));
    }
    let compiled = compile(base.app_dir.as_deref()).map_err(CaptureError::Failed)?;
    let mut written = 0;
    for line in registry::listing(&base.apps) {
        let (id, variant) = line.split_once('#').unwrap_or((line.as_str(), "default"));
        let selection = registry::resolve(&line, &base.apps).map_err(CaptureError::Failed)?;
        if only.is_some_and(|wanted| wanted != selection) {
            continue;
        }
        let dir = out.join(id);
        std::fs::create_dir_all(&dir)
            .map_err(|e| CaptureError::Failed(format!("cannot create {}: {e}", dir.display())))?;
        let component = component_of_story(id);
        for (theme_name, theme) in CAPTURE_THEMES {
            for (viewport_name, viewport, size) in CAPTURE_VIEWPORTS {
                let options = Options {
                    foundations: false,
                    selection,
                    theme,
                    viewport,
                    chrome: false,
                    // Motion parked: the web capture freezes its animations at the end of one turn, so a spinner is at its start.
                    reduced_motion: true,
                    size,
                    ..base.clone()
                };
                let stem = format!("{variant}.{theme_name}.{viewport_name}");
                let ui = build(&compiled, &options).map_err(CaptureError::Failed)?;
                ui.show()
                    .map_err(|e| CaptureError::Failed(format!("show failed: {e}")))?;
                run_after_render(&ui, &options);
                snapshot_to_png(&ui, &dir.join(format!("{stem}.png")))?;
                let (origin, parts) = geometry(&ui, component);
                write_geometry(&dir.join(format!("{stem}.json")), origin, &parts)?;
                // The platform keeps every shown window alive: hide this one and drop it, or memory grows with each capture.
                ui.hide()
                    .map_err(|e| CaptureError::Failed(format!("hide failed: {e}")))?;
                drop(ui);
                written += 1;
            }
        }
    }
    Ok(written)
}

/// Slint's own element types. Some share a name with a themed component (`Image`), so they never start a component instance.
#[cfg(not(target_arch = "wasm32"))]
const BUILT_IN_TYPES: [&str; 1] = ["Image"];

/// The id of the element that is the story card: the box every part is measured against (see [`geometry`]).
#[cfg(not(target_arch = "wasm32"))]
const STORY_CARD_ID: &str = "GalleryWindow::story-card";

/// The boxes of the parts of `component` in the story card, in tree order, keyed `name`, `name#2`, `name#3`, ... for the
/// first, second, third instance of a part name (the web capture numbers the same way). A box is relative to the origin of
/// the story card (`story-card` in gallery.slint), the capture frame of the parity plan. The walk visits the window's
/// elements in order. A part is an element whose id names one of the component's slots (see [`part_name`]). An instance of
/// any themed component (the nested ones too, as on the web) starts at its root element, found by its type name (the root element has no id of its own, see the design
/// README, phase 0, finding 6), and gives the part `root`. When no element has the component's type name, the first element
/// of the component is the root, once. Empty when the design data has no theme for `component`.
#[cfg(not(target_arch = "wasm32"))]
pub fn geometry(ui: &ComponentInstance, component: &str) -> ((f32, f32), Vec<(String, Rect)>) {
    use i_slint_backend_testing::ElementRoot as _;
    use std::ops::ControlFlow;

    if design_slots(component).is_none() {
        return ((0.0, 0.0), Vec::new());
    }
    let wanted = normalise(component);
    let mut origin: Option<(f32, f32)> = None;
    let mut has_own_root = false;
    let mut ordered: Vec<(&'static str, Rect)> = Vec::new();
    let mut first_of_component: Option<Rect> = None;
    // For each instance root pushed to `ordered`: its index and the normalised type name.
    let mut instance_roots: Vec<(usize, String)> = Vec::new();
    ui.root_element().visit_descendants(|element| {
        let position = element.absolute_position();
        let size = element.size();
        let rect = Rect {
            x: position.x,
            y: position.y,
            w: size.width,
            h: size.height,
        };
        if element.id().is_some_and(|id| id.as_str() == STORY_CARD_ID) {
            origin = Some((rect.x, rect.y));
        }
        // The web emits the parts of every themed component in the story, nested ones too, so an instance of any themed
        // component gives its own `root`.
        let type_name = element.type_name();
        let type_name = type_name
            .as_ref()
            .map(|name| name.as_str())
            .filter(|name| !BUILT_IN_TYPES.contains(name));
        let is_instance_root = type_name.is_some_and(|name| design_slots(name).is_some());
        // An instance that the owning component names after one of its own slots (the Chip's `remove` Button) is that
        // slot, not a `root`: the web overrides the nested component's `data-part` the same way.
        let names_owner_slot = is_instance_root
            && element.id().is_some_and(|id| {
                id.as_str().split_once("::").is_some_and(|(owner, _)| {
                    let owner = themed_owner(owner);
                    design_slots(owner)
                        .and_then(|slots| part_name(id.as_str(), owner, slots))
                        .is_some_and(|part| part != "root")
                })
            });
        if is_instance_root && !names_owner_slot {
            instance_roots.push((ordered.len(), type_name.map(normalise).unwrap_or_default()));
            ordered.push(("root", rect));
            has_own_root |= type_name.is_some_and(|name| normalise(name) == wanted);
        }
        let Some(id) = element.id() else {
            return ControlFlow::<()>::Continue(());
        };
        let id = id.as_str();
        let Some((owner, _)) = id.split_once("::") else {
            return ControlFlow::Continue(());
        };
        let owner = themed_owner(owner);
        let Some(owner_slots) = design_slots(owner) else {
            return ControlFlow::Continue(());
        };
        // An inner element named `root-inner` is the web `root` when that is smaller than the instance (the titled
        // Avatar: the web root is the circle, the row around it is `wrapper`): it replaces the instance's rectangle.
        if is_inner_root(id) {
            if let Some((index, _)) = instance_roots
                .iter()
                .rev()
                .find(|(_, owner_type)| *owner_type == normalise(owner))
            {
                ordered[*index].1 = rect;
            }
            return ControlFlow::Continue(());
        }
        // An element named `<name>-instance` stands for a nested component the web draws there (an Icon is an Image on Slint):
        // it is that component's own `root` part.
        if is_instance_marker(id) {
            ordered.push(("root", rect));
            return ControlFlow::Continue(());
        }
        let of_story = is_component_element(id, component);
        if of_story {
            first_of_component.get_or_insert(rect);
        }
        if let Some(part) = part_name(id, owner, owner_slots) {
            // An element that is both an instance root and named `root` is one part, not two.
            if part == "root" && is_instance_root {
                has_own_root |= of_story;
            } else {
                ordered.push((part, rect));
                has_own_root |= of_story && part == "root";
            }
        }
        ControlFlow::Continue(())
    });
    if let Some(rect) = first_of_component.filter(|_| !has_own_root) {
        ordered.insert(0, ("root", rect));
    }
    let (ox, oy) = origin.unwrap_or((0.0, 0.0));
    let mut counts: std::collections::HashMap<&'static str, usize> =
        std::collections::HashMap::new();
    let parts = ordered
        .into_iter()
        .map(|(part, rect)| {
            let n = counts.entry(part).or_insert(0);
            *n += 1;
            let key = if *n == 1 {
                part.to_string()
            } else {
                format!("{part}#{n}")
            };
            let local = Rect {
                x: rect.x - ox,
                y: rect.y - oy,
                w: rect.w,
                h: rect.h,
            };
            (key, local)
        })
        .collect();
    ((ox, oy), parts)
}

/// Writes the card origin and the parts as `{"origin": {"x", "y"}, "parts": {"<part>": {"x", "y", "w", "h"}}}`, the format the web capture also writes. The keys keep
/// the tree order of [`geometry`].
#[cfg(not(target_arch = "wasm32"))]
fn write_geometry(
    path: &Path,
    origin: (f32, f32),
    parts: &[(String, Rect)],
) -> Result<(), CaptureError> {
    let map: serde_json::Map<String, serde_json::Value> = parts
        .iter()
        .map(|(name, r)| {
            (
                name.clone(),
                serde_json::json!({ "x": r.x, "y": r.y, "w": r.w, "h": r.h }),
            )
        })
        .collect();
    let text = serde_json::to_string_pretty(
        &serde_json::json!({ "origin": { "x": origin.0, "y": origin.1 }, "parts": map }),
    )
    .map_err(|e| CaptureError::Failed(format!("could not encode {}: {e}", path.display())))?;
    std::fs::write(path, format!("{text}\n"))
        .map_err(|e| CaptureError::Failed(format!("could not write {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    #[test]
    fn part_names_map_from_element_ids() {
        let slots = ["root", "label", "leadingIcon"];
        assert_eq!(
            part_name("Button::leading-icon", "Button", &slots),
            Some("leadingIcon")
        );
        assert_eq!(part_name("Button::label", "Button", &slots), Some("label"));
        assert_eq!(
            part_name("Button::label-2", "Button", &slots),
            Some("label")
        );
        assert_eq!(part_name("Button::root", "Button", &slots), Some("root"));
        assert_eq!(part_name("Button::nope", "Button", &slots), None);
        assert_eq!(part_name("Card::label", "Button", &slots), None);
        assert_eq!(part_name("Button", "Button", &slots), None);
        assert_eq!(part_name("Button::a::label", "Button", &slots), None);
    }

    #[test]
    fn inner_root_ids_are_recognised() {
        assert!(is_inner_root("Avatar::root-inner"));
        assert!(!is_inner_root("Avatar::root-inner-2"));
        assert!(!is_inner_root("Avatar::root"));
        assert!(!is_inner_root("Avatar"));
    }

    #[test]
    fn component_names_compare_without_case_or_dashes() {
        let slots = ["root", "base", "more"];
        assert_eq!(
            part_name("AvatarGroup::more", "avatar-group", &slots),
            Some("more")
        );
        assert_eq!(part_name("AvatarStack::more", "avatar-group", &slots), None);
        assert_eq!(
            component_of_story("components/avatar-group"),
            "avatar-group"
        );
        assert_eq!(component_of_story("foundations/tokens"), "tokens");
    }

    #[test]
    fn design_slots_come_from_the_theme_of_the_component() {
        let slots = design_slots("button").expect("the design data has a button theme");
        assert!(slots.contains(&"leadingIcon"), "{slots:?}");
        assert_eq!(design_slots("button"), design_slots("Button"));
        assert_eq!(design_slots("no-such-component"), None);
    }

    #[test]
    fn every_generated_story_has_a_theme_for_its_parts() {
        // Every generated Tier 1 story names a component with a theme, so its parts can be found.
        for story in rimelight_design::stories_data::STORIES {
            let component = component_of_story(story.id);
            assert!(
                design_slots(component).is_some(),
                "{} has no theme for {component}",
                story.id
            );
        }
    }

    use slint::platform::{Key, WindowEvent};
    use slint::{Model as _, SharedString};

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
        let rows = sidebar_rows(&[]);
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
        assert_eq!(rows.row_count(), sidebar_rows(&[]).len());

        // The toolbar: the focus action gives the first chip (Light) focus. Tab moves to Dark, Space chooses it.
        set(&ui, "story", number(0));
        ui.invoke("focus-first", &[]).expect("focus-first");
        press(&ui, Key::Tab);
        press(&ui, Key::Space);
        assert_eq!(
            get_int(&ui, "theme-index"),
            1,
            "Tab then Space chooses the Dark chip"
        );
        assert!(is_dark(&ui));

        // Focus is on Dark (index 1). Chips in tab order: Light, Dark, System, en, pt, Desktop, Tablet, Phone, 100, 125,
        // 150, 200, Motion on, Reduced. Nine Tabs reach 150 percent (index 10); Return chooses it.
        for _ in 0..9 {
            press(&ui, Key::Tab);
        }
        press(&ui, Key::Return);
        assert_eq!(
            get_int(&ui, "scale-index"),
            2,
            "Tab to 150 percent and Return chooses it"
        );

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
        assert!(sidebar_rows(&options.apps).len() > sidebar_rows(&[]).len());
    }
}
