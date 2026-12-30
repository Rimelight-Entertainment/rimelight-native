//! The app: one shared state on the UI thread, reached from callbacks and from worker threads (through
//! `slint::invoke_from_event_loop` and `with_app`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use rimelight_ui_kit::toast::{Dismiss, Toast, Tone, announce_toast, take_announced};
use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

use media_nav::Route;
use rimelight_shell::Routes;
use rimelight_shell::desk::Desk;
use rimelight_shell::tabs::{PageTab, StripMenu};
use rimelight_shell::tile_drop::STRIP_HEIGHT;
use rimelight_shell::tiles::{Edge, GROUP_CAP, GroupId, Orientation, TileLayout};
use rimelight_shell::workspace::{MemoryStore, Saver, Workspaces};

use crate::files::{self, Kind};
use crate::prefs::{self, Prefs};
use crate::ui::{self, ToastItem, UiPalette};
use crate::{cameractl, capturectl, filesctl, mediactl, settingsctl, textctl, viewer};

pub struct App {
    pub ui: ui::AppWindow,
    pub prefs: RefCell<Prefs>,
    pub recents: RefCell<Vec<PathBuf>>,
    /// The tabs and the split view.
    pub panes: Panes,
    /// The open files. Each has a tab, and a slot here that is also its row in the window's lists.
    pub pics: Slots<viewer::ViewState>,
    pub players: Slots<mediactl::MediaState>,
    pub texts: Slots<textctl::TextState>,
    pub cap: RefCell<capturectl::CaptureState>,
    pub camera: RefCell<cameractl::CameraState>,
    pub explorer: RefCell<filesctl::ExplorerState>,
    pub tray: RefCell<Option<ui::Tray>>,
    pub hotkeys: RefCell<Option<crate::hotkeys::Hotkeys>>,
    /// A downloaded update waiting to be applied.
    pub update: RefCell<Option<Box<rimelight_update::UpdateInfo>>>,
    /// The setup window of the installer's first run, while it is open.
    pub setup: RefCell<Option<ui::SetupWindow>>,
    /// True when started with --background (no window until asked for).
    pub background_start: Cell<bool>,
    pub toast_timer: slint::Timer,
    pub tick: slint::Timer,
    pub slow_tick: slint::Timer,
}

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// Runs `f` with the app, if it exists (UI thread only).
pub fn with_app(f: impl FnOnce(&Rc<App>)) {
    let app = APP.with(|a| a.borrow().clone());
    if let Some(app) = app {
        f(&app);
    }
}

/// Stops playback and recordings and releases the app while the thread is still alive (sound devices must not be
/// closed during process exit).
pub fn shutdown() {
    let app = APP.with(|a| a.borrow_mut().take());
    if let Some(app) = app {
        for play in mediactl::plays(&app) {
            play.media.borrow_mut().take_player();
        }
        cameractl::stop_all_now(&app);
        capturectl::stop_all_now(&app);
        app.tray.borrow_mut().take();
        app.hotkeys.borrow_mut().take();
        // Quitting with a downloaded update: it is applied on the way out, so the next start is new.
        if let (Some(info), Some(updater)) = (app.update.borrow_mut().take(), crate::updater()) {
            updater.apply_on_exit(&info);
        }
    }
}

/// Runs `f` with the app on the UI thread, from any thread.
pub fn post(f: impl FnOnce(&Rc<App>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with_app(f));
}

pub fn build(background: bool) -> Result<Rc<App>, slint::PlatformError> {
    let ui = ui::AppWindow::new()?;
    // The window draws its own frame: the title bar moves, minimises, maximises and closes it.
    rimelight_platform::wire_frame!(ui, ui::WindowCtl);
    // Media has no routes, so `Router.navigate` is a no-op. It logs once, so a markup link that reaches it is visible.
    ui::style::install_ui_strings(&ui, false);
    ui::style::install_ui(&ui, |href| {
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| {
            eprintln!("rimelight media: Router.navigate({href}) ignored: Media has no routes");
        });
    });
    let app = Rc::new(App {
        ui,
        prefs: RefCell::new(Prefs::load()),
        recents: RefCell::new(prefs::load_recents()),
        panes: Panes::new(),
        pics: RefCell::default(),
        players: RefCell::default(),
        texts: RefCell::default(),
        cap: RefCell::new(capturectl::CaptureState::default()),
        camera: RefCell::new(cameractl::CameraState::default()),
        explorer: RefCell::new(filesctl::ExplorerState::default()),
        tray: RefCell::new(None),
        hotkeys: RefCell::new(None),
        update: RefCell::new(None),
        setup: RefCell::new(None),
        background_start: Cell::new(background),
        toast_timer: slint::Timer::default(),
        tick: slint::Timer::default(),
        slow_tick: slint::Timer::default(),
    });
    APP.with(|a| *a.borrow_mut() = Some(Rc::clone(&app)));
    wire_lists(&app);
    wire_shell(&app);
    wire_panes(&app);
    crate::keymap::refresh_shortcuts();
    wire_toasts(&app);
    viewer::wire(&app);
    mediactl::wire(&app);
    capturectl::wire(&app);
    cameractl::wire(&app);
    settingsctl::wire(&app);
    textctl::wire(&app);
    filesctl::wire(&app);
    refresh_recents(&app);
    settingsctl::apply_theme(&app);
    sync(&app);
    Ok(app)
}

/// The window's lists of open files, one row per slot (see `take_slot`).
fn wire_lists(app: &Rc<App>) {
    fn list<T: Clone + 'static>() -> ModelRc<T> {
        ModelRc::new(VecModel::from(Vec::new()))
    }
    let v = app.ui.global::<ui::Viewer>();
    v.set_docs(list());
    v.set_live(list());
    v.set_pictures(list());
    v.set_loupes(list());
    let p = app.ui.global::<ui::Player>();
    p.set_docs(list());
    p.set_live(list());
    p.set_frames(list());
    let d = app.ui.global::<ui::TextDoc>();
    d.set_docs(list());
    d.set_live(list());
    d.set_texts(list());
}

fn wire_shell(app: &Rc<App>) {
    let shell = app.ui.global::<ui::MediaShell>();
    shell.on_open_file(|| with_app(open_dialog));
    shell.on_rename(|name| with_app(move |a| rename_current(a, &name)));
    shell.on_open_recent(|i| {
        with_app(|a| {
            if let Some(p) = recent_at(a, i as usize) {
                open_path(a, &p);
            }
        })
    });
    shell.on_pick_recents_kind(|kind| {
        with_app(|a| {
            a.ui.global::<ui::MediaShell>().set_recents_kind(kind);
            refresh_recents(a);
        })
    });
    // Clears the files of the type picked on Home.
    shell.on_clear_recents(|| {
        with_app(|a| {
            let kind = a.ui.global::<ui::MediaShell>().get_recents_kind();
            {
                let mut list = a.recents.borrow_mut();
                list.retain(|p| kind != "all" && kind != recent_kind(p));
                prefs::save_recents(&list);
            }
            refresh_recents(a);
        })
    });
    shell.on_go(|page| with_app(|a| go(a, &page)));
    shell.on_key(|text, ctrl, shift, alt, meta| {
        let mut handled = false;
        with_app(|a| handled = on_key(a, &text, ctrl, shift, alt, meta));
        handled
    });

    shell.on_close_tab(|| with_app(close_front));
    shell.on_confirm_answer(|choice| with_app(|a| take_ask_answer(a, choice)));
    // The cast button of the title bar.
    rimelight_platform::wire_cast!(app.ui, ui::CastCtl, || {
        let mut file = None;
        with_app(|a| file = cast_file(a));
        file
    });

    // Closing the window closes every tab (after asking about unsaved changes): it means "I'm done"; minimise keeps
    // things open. Then stay in the tray when "keep running" is on, otherwise quit.
    app.ui.window().on_close_requested(|| {
        // Each unsaved file asks in the window, one after another, and the close goes on from the last answer;
        // finish_close hides the window or quits.
        with_app(|a| settle_all(a, open_files(a).into()));
        slint::CloseRequestResponse::KeepWindowShown
    });

    // Files dropped on the window open; hovering highlights the home page drop zone.
    use slint::winit_030::{EventResult, WinitWindowAccessor as _, winit};
    app.ui.window().on_winit_window_event(|_w, event| {
        match event {
            winit::event::WindowEvent::HoveredFile(_) => {
                HOVERED.with(|h| h.set(h.get() + 1));
                with_app(|a| a.ui.global::<ui::MediaShell>().set_drop_hover(true))
            }
            winit::event::WindowEvent::HoveredFileCancelled => {
                HOVERED.with(|h| h.set(0));
                with_app(|a| a.ui.global::<ui::MediaShell>().set_drop_hover(false))
            }
            winit::event::WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                with_app(move |a| {
                    a.ui.global::<ui::MediaShell>().set_drop_hover(false);
                    // An image dropped while marking up (or on a canvas) comes in as a picture mark, or the canvas.
                    let marking = front_pic(a)
                        .filter(viewer::in_markup)
                        .filter(|_| files::kind_of(&path) == Some(Kind::Image));
                    match marking {
                        Some(pic) => viewer::drop_picture(&pic, &path),
                        None => queue_drop(a, path.clone()),
                    }
                });
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// Media's pages for the shared tabs and split view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaRoutes;

impl Routes for MediaRoutes {
    /// Media has no rail.
    type Area = ();
    const HOME_ROUTE: &'static str = "/home";
    const HOME_AREA: () = ();

    fn title(route: &str) -> Option<String> {
        let mut title = None;
        with_app(|a| title = Some(page_title(a, Route::from_route(route)).0));
        title
    }

    fn area_id((): ()) -> &'static str {
        "media"
    }

    fn area_from_id(id: &str) -> Option<()> {
        (id == "media").then_some(())
    }
}

/// The tabs, the panes, and what the window draws of them.
pub struct Panes {
    desk: Desk<MediaRoutes>,
    /// The panes on screen. Its rows are changed in place, so the pages stay as they are when only their place changes.
    rows: Rc<VecModel<ui::MediaPane>>,
    /// The tab strip of each pane, by the pane's id.
    tabs: RefCell<HashMap<i32, Rc<VecModel<ui::TabStripItem>>>>,
    handles: Rc<VecModel<ui::TileHandle>>,
    /// The page of every pane at the last `sync`, and the one with the focus.
    shown: RefCell<Vec<Route>>,
    front: Cell<Route>,
    /// The size of each page on screen, in logical pixels.
    sizes: RefCell<Vec<(Route, f32, f32)>>,
    /// The page area's height, which a drag from the top row needs.
    height: Cell<f32>,
    /// Files whose tabs were closed, the newest last, for "Reopen closed tab".
    closed: RefCell<Vec<PathBuf>>,
}

/// Closed tabs kept for "Reopen closed tab".
const CLOSED_MAX: usize = 20;

impl Panes {
    fn new() -> Self {
        // The tabs are not kept between starts: Media opens on Home.
        let desk = Desk::new(
            Workspaces::default(),
            Saver::new(Rc::new(MemoryStore::default()), None),
        );
        desk.ensure_workspace();
        Panes {
            desk,
            rows: Rc::default(),
            tabs: RefCell::default(),
            handles: Rc::default(),
            shown: RefCell::default(),
            front: Cell::new(Route::Home),
            sizes: RefCell::default(),
            height: Cell::new(0.0),
            closed: RefCell::default(),
        }
    }

    /// Where the tab of `page` is: its pane, and its place there.
    fn find(&self, page: Route) -> Option<(GroupId, usize)> {
        let route = page.path();
        let all = self.desk.workspaces();
        let tiles = all.active_tiles()?;
        tiles.groups().into_iter().find_map(|id| {
            let pages = &tiles.group(id)?.tabs().pages;
            let at = pages.iter().position(|t| t.history.current() == route)?;
            Some((id, at))
        })
    }

    /// The pages of pane `id` that have tabs, in the order of its strip.
    fn tabs_of(&self, id: GroupId) -> Vec<Route> {
        let all = self.desk.workspaces();
        all.active_tiles()
            .and_then(|tiles| tiles.group(id))
            .map(|group| {
                let pages = group.tabs().pages.iter();
                pages
                    .map(|t| Route::from_route(t.history.current()))
                    .filter(|p| p.has_tab())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The page each pane shows.
    fn pages(&self) -> Vec<Route> {
        let all = self.desk.workspaces();
        let Some(tiles) = all.active_tiles() else {
            return Vec::new();
        };
        tiles
            .groups()
            .into_iter()
            .filter_map(|id| tiles.group(id)?.tabs().active_route())
            .map(|route| Route::from_route(&route))
            .collect()
    }

    /// Home and Files are kept as one tab at the end of a pane's list, which the strip leaves out: it is there only while the
    /// pane shows it. So a tab's place in the strip is its place in the list. A pane with nothing else shows Home.
    fn tidy(&self) {
        let mut all = self.desk.workspaces_mut();
        let Some(tiles) = all.active_tiles_mut() else {
            return;
        };
        for id in tiles.groups() {
            let Some(group) = tiles.group_mut(id) else {
                continue;
            };
            let tabs = group.tabs_mut();
            let has_tab = |t: &PageTab| Route::from_route(t.history.current()).has_tab();
            let bare = tabs.pages.get(tabs.active).filter(|t| !has_tab(t)).cloned();
            let before = tabs.pages.iter().take(tabs.active);
            let place = before.filter(|t| has_tab(t)).count();
            tabs.pages.retain(has_tab);
            match bare {
                Some(tab) => tabs.pages.push(tab),
                None if tabs.pages.is_empty() => {
                    tabs.push_tab(MediaRoutes::HOME_ROUTE, "Home");
                }
                None => {
                    tabs.active = place.min(tabs.pages.len() - 1);
                    continue;
                }
            }
            tabs.active = tabs.pages.len() - 1;
        }
    }

    /// The strip's rows for pane `id`: the same model for the life of the pane, so a drag of a tab goes on while it is redrawn.
    fn strip(&self, id: i32, titles: &[String]) -> ModelRc<ui::TabStripItem> {
        let model = self.tabs.borrow_mut().entry(id).or_default().clone();
        let items = titles.iter().map(|title| ui::TabStripItem {
            label: title.as_str().into(),
            short_label: title
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect::<String>())
                .unwrap_or_default()
                .into(),
        });
        replace_rows(&model, items.collect());
        model.into()
    }
}

/// Puts `rows` into a model. A row that is the same is left alone, so nothing that reads it is drawn again.
fn replace_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    for (at, row) in rows.into_iter().enumerate() {
        match model.row_data(at) {
            Some(old) if old == row => {}
            Some(_) => model.set_row_data(at, row),
            None => model.push(row),
        }
    }
}

/// The open files of one kind, by slot: a slot is empty once its file is closed, and the next file opened takes it.
pub type Slots<T> = RefCell<Vec<Option<Rc<RefCell<T>>>>>;

/// Fills the first empty slot with a new state. True with it when the slot is a new one, which needs its rows in the window.
pub fn take_slot<T: Default>(slots: &Slots<T>) -> (usize, bool) {
    let mut slots = slots.borrow_mut();
    let empty = slots.iter().position(Option::is_none);
    let slot = empty.unwrap_or_else(|| {
        slots.push(None);
        slots.len() - 1
    });
    slots[slot] = Some(Rc::default());
    (slot, empty.is_none())
}

pub fn free_slot<T>(slots: &Slots<T>, slot: usize) {
    if let Some(state) = slots.borrow_mut().get_mut(slot) {
        *state = None;
    }
}

/// Adds an empty row to one of the window's lists (each is a `VecModel`, see `build`).
pub fn push_row<T: Clone + Default + 'static>(model: &ModelRc<T>) {
    if let Some(rows) = model.as_any().downcast_ref::<VecModel<T>>() {
        rows.push(T::default());
    }
}

thread_local! {
    static TICKET: Cell<u64> = const { Cell::new(0) };
}

/// A number never given before. Background work holds the one of its start, and its result is dropped when the file has
/// another by then (another file may have taken the slot).
pub fn next_ticket() -> u64 {
    TICKET.with(|t| {
        t.set(t.get() + 1);
        t.get()
    })
}

/// The page with the focus: the toolbar, the bottom bar, the title and the keys are its own.
pub fn front(app: &Rc<App>) -> Route {
    app.panes
        .desk
        .active_route()
        .map_or(Route::Home, |route| Route::from_route(&route))
}

/// Shows a page: its tab comes to the front in the pane that has it, or it opens in the pane with the focus.
pub fn show(app: &Rc<App>, page: Route) {
    let desk = &app.panes.desk;
    // Home opens where the focus is, whatever the other panes show.
    let open = (page != Route::Home)
        .then(|| app.panes.find(page))
        .flatten();
    match open {
        Some((pane, at)) => {
            desk.focus(pane);
            desk.select(at);
        }
        None => desk.open_new_tab(&page.path(), &page_title(app, page).0),
    }
    sync(app);
}

/// Gives the focus to the pane that shows `page`, after a click in it.
pub fn focus_page(app: &Rc<App>, page: Route) {
    if front(app) == page {
        return;
    }
    if let Some((pane, _)) = app.panes.find(page) {
        focus_pane(app, pane.0 as i32);
    }
}

/// Runs `f` for a click on a page that has one copy (Files, the recorder, the camera): its pane takes the focus first.
pub fn on_page(page: Route, f: impl FnOnce(&Rc<App>)) {
    with_app(|a| {
        focus_page(a, page);
        f(a);
    });
}

fn focus_pane(app: &Rc<App>, pane: i32) -> bool {
    let desk = &app.panes.desk;
    let Ok(id) = u32::try_from(pane).map(GroupId) else {
        return false;
    };
    let before = desk.focused_group();
    if !desk.focus(id) {
        return false;
    }
    if before != Some(id) {
        sync(app);
    }
    true
}

/// The size of the pane that shows `page`, in physical pixels; None while no pane does.
pub fn pane_size(app: &Rc<App>, page: Route) -> Option<(u32, u32)> {
    let scale = app.ui.window().scale_factor();
    let sizes = app.panes.sizes.borrow();
    let (_, w, h) = sizes.iter().find(|(p, ..)| *p == page)?;
    (*w > 0.0 && *h > 0.0).then_some(((w * scale) as u32, (h * scale) as u32))
}

/// Draws the panes, the strips and what follows the focus. Every change of the tabs or the panes ends here.
pub fn sync(app: &Rc<App>) {
    let panes = &app.panes;
    panes.tidy();
    textctl::docs(app).iter().for_each(textctl::keep_caret);
    let shell = app.ui.global::<ui::MediaShell>();
    // Full screen shows the focused pane alone.
    let alone = app.ui.global::<ui::WindowCtl>().get_full_screen();
    let (views, bars) = panes.desk.layout(alone);
    let mut rows = Vec::new();
    let mut sizes = Vec::new();
    for view in views {
        let page = Route::from_route(&view.route);
        let id = view.rect.id.0 as i32;
        let count = view
            .titles
            .len()
            .saturating_sub(usize::from(!page.has_tab()));
        sizes.push((page, view.rect.w, view.rect.h));
        rows.push(ui::MediaPane {
            id,
            x: view.rect.x,
            y: view.rect.y,
            w: view.rect.w,
            h: view.rect.h,
            focused: view.focused,
            kind: page.kind().into(),
            slot: page.slot().map_or(-1, |s| s as i32),
            tabs: panes.strip(id, &view.titles[..count]),
            active: if page.has_tab() {
                view.active as i32
            } else {
                -1
            },
            pinned_count: view.pinned as i32,
        });
    }
    panes
        .tabs
        .borrow_mut()
        .retain(|id, _| rows.iter().any(|row| row.id == *id) || alone);
    let bars = bars.into_iter().map(|bar| ui::TileHandle {
        x: bar.x,
        y: bar.y,
        w: bar.w,
        h: bar.h,
        vertical_bar: bar.orientation == Orientation::Horizontal,
    });
    panes.sizes.replace(sizes);
    shell.set_split(rows.len() > 1);
    replace_rows(&panes.rows, rows);
    replace_rows(&panes.handles, bars.collect());

    let now = panes.pages();
    let before = panes.shown.replace(now.clone());
    for page in before.iter().filter(|p| !now.contains(p)) {
        page_hidden(app, *page);
    }
    for page in now.iter().filter(|p| !before.contains(p)) {
        page_shown(app, *page);
    }

    let page = front(app);
    let was = panes.front.replace(page);
    shell.set_slot(page.slot().map_or(-1, |s| s as i32));
    shell.set_kind(page.kind().into());
    if was != page {
        // The text box of a picture is ended before another page has the focus.
        if let Route::Image(slot) = was
            && let Some(pic) = viewer::pic(app, slot)
        {
            viewer::end_text(&pic);
        }
        match page {
            Route::Text(slot) => {
                if let Some(doc) = textctl::text_doc(app, slot) {
                    textctl::take_keyboard(&doc);
                }
            }
            _ => {
                // An editor that went away with its tab does not report that it lost the keyboard.
                shell.set_field_focus(false);
                shell.set_keys_serial(shell.get_keys_serial() + 1);
            }
        }
    }
    let name = page_name(app, page);
    if shell.get_page() != name {
        shell.set_page(name.into());
        crate::keymap::refresh_shortcuts();
    }
    update_title(app);
}

/// No pane shows the page any more.
fn page_hidden(app: &Rc<App>, page: Route) {
    match page {
        Route::Image(slot) => {
            if let Some(pic) = viewer::pic(app, slot) {
                viewer::slideshow_stop(&pic);
            }
        }
        Route::Player(slot) => {
            if let Some(play) = mediactl::play(app, slot) {
                mediactl::leaving(&play);
            }
        }
        Route::Camera => cameractl::leave(app),
        _ => {}
    }
}

/// A pane shows the page, which none did before.
fn page_shown(app: &Rc<App>, page: Route) {
    match page {
        Route::Camera => cameractl::enter(app),
        Route::Voice => capturectl::refresh_takes(app),
        Route::Files => filesctl::enter(app),
        _ => {}
    }
}

/// The page's name for the keys, the shortcut list and `--page`: a player is "video" or "audio" by its file.
fn page_name(app: &Rc<App>, page: Route) -> &'static str {
    match page {
        Route::Player(slot) => match mediactl::play(app, slot) {
            Some(play) if mediactl::is_video(&play) => "video",
            _ => "audio",
        },
        other => other.kind(),
    }
}

/// Goes to a page by its name: Home, Files, the recorder or the camera. A kind of file goes to its last tab, when one is
/// open.
pub fn go(app: &Rc<App>, name: &str) {
    let page = match name {
        "home" => Route::Home,
        "files" => Route::Files,
        "voice" => Route::Voice,
        "camera" => Route::Camera,
        kind => {
            let groups = app
                .panes
                .desk
                .workspaces()
                .active_tiles()
                .map(TileLayout::groups)
                .unwrap_or_default();
            let mut tabs = groups.into_iter().flat_map(|id| app.panes.tabs_of(id));
            match tabs.rfind(|p| page_name(app, *p) == kind) {
                Some(page) => page,
                None => return,
            }
        }
    };
    show(app, page);
}

/// The page's name in its tab and in the title bar, and its file's name when it has a file (that one can be renamed).
fn page_title(app: &Rc<App>, page: Route) -> (String, String) {
    let file = match page {
        Route::Image(slot) => viewer::pic(app, slot).and_then(|p| p.view.borrow().path.clone()),
        Route::Player(slot) => {
            mediactl::play(app, slot).and_then(|p| p.media.borrow().path.clone())
        }
        Route::Text(slot) => {
            textctl::text_doc(app, slot).and_then(|d| d.text.borrow().path.clone())
        }
        _ => None,
    };
    if let Some(path) = file {
        let name = files::file_name(&path);
        return (name.clone(), name);
    }
    // What a tab with no file is called.
    let title = match page {
        Route::Image(slot)
            if viewer::pic(app, slot).is_some_and(|pic| pic.view.borrow().canvas) =>
        {
            "Canvas"
        }
        Route::Image(_) => "Snip",
        Route::Text(_) => "Untitled",
        page => page.entry().map_or("", |entry| entry.title),
    };
    (title.to_string(), String::new())
}

/// Reads the names of the open files again, for the tabs and the title bar. The window title (taskbar) adds the app name in
/// Slint.
pub fn update_title(app: &Rc<App>) {
    let panes = &app.panes;
    panes.desk.workspaces_mut().refresh_titles();
    let alone = app.ui.global::<ui::WindowCtl>().get_full_screen();
    for view in panes.desk.layout(alone).0 {
        let bare = !Route::from_route(&view.route).has_tab();
        let count = view.titles.len().saturating_sub(usize::from(bare));
        panes.strip(view.rect.id.0 as i32, &view.titles[..count]);
    }
    let (title, name) = page_title(app, front(app));
    let shell = app.ui.global::<ui::MediaShell>();
    shell.set_title_name(name.into());
    shell.set_title(title.into());
}

/// Takes the page's tab away. `file` is kept for "Reopen closed tab".
pub fn remove_tab(app: &Rc<App>, page: Route, file: Option<PathBuf>) {
    if let Some(path) = file {
        let mut closed = app.panes.closed.borrow_mut();
        closed.retain(|p| *p != path);
        closed.push(path);
        if closed.len() > CLOSED_MAX {
            closed.remove(0);
        }
    }
    let Some((pane, at)) = app.panes.find(page) else {
        return;
    };
    {
        let mut all = app.panes.desk.workspaces_mut();
        if let Some(group) = all.active_tiles_mut().and_then(|t| t.group_mut(pane)) {
            group.tabs_mut().close(at);
        }
        // A pane with no tab left closes, unless it is the only one.
        all.tidy_active();
    }
    sync(app);
}

/// Asks about the page's unsaved changes, with the page in front, then runs `then`. Cancel stops it.
fn settle(app: &Rc<App>, page: Route, then: impl FnOnce(&Rc<App>) + 'static) {
    match page {
        Route::Image(slot) => {
            if let Some(pic) = viewer::pic(app, slot) {
                if viewer::unsaved(&pic) {
                    show(app, page);
                }
                return viewer::settle(&pic, move |p| then(p));
            }
        }
        Route::Text(slot) => {
            if let Some(doc) = textctl::text_doc(app, slot) {
                if textctl::is_dirty(&doc) {
                    show(app, page);
                }
                return textctl::settle(&doc, move |d| then(d));
            }
        }
        _ => {}
    }
    then(app);
}

/// Closes pages one after another, asking about the unsaved changes of each. Cancel keeps that one and the rest.
fn close_pages(app: &Rc<App>, mut pages: VecDeque<Route>) {
    let Some(page) = pages.pop_front() else {
        return;
    };
    settle(app, page, move |a| {
        drop_page(a, page);
        close_pages(a, pages);
    });
}

/// Closes a page with nothing asked.
fn drop_page(app: &Rc<App>, page: Route) {
    match page {
        Route::Image(slot) => {
            if let Some(pic) = viewer::pic(app, slot) {
                viewer::close(&pic);
            }
        }
        Route::Player(slot) => {
            if let Some(play) = mediactl::play(app, slot) {
                mediactl::close(&play);
            }
        }
        Route::Text(slot) => {
            if let Some(doc) = textctl::text_doc(app, slot) {
                textctl::close(&doc);
            }
        }
        other => remove_tab(app, other, None),
    }
}

/// Every open file, in the order of the slots.
fn open_files(app: &Rc<App>) -> Vec<Route> {
    let pics = viewer::pics(app).into_iter().map(|p| Route::Image(p.slot));
    let plays = mediactl::plays(app)
        .into_iter()
        .map(|p| Route::Player(p.slot));
    let docs = textctl::docs(app).into_iter().map(|d| Route::Text(d.slot));
    pics.chain(plays).chain(docs).collect()
}

/// Asks about every file's unsaved changes in turn, then runs `finish_close`. Nothing closes before all are answered.
fn settle_all(app: &Rc<App>, mut pages: VecDeque<Route>) {
    match pages.pop_front() {
        Some(page) => settle(app, page, move |a| settle_all(a, pages)),
        None => finish_close(app),
    }
}

/// Opens the file of the last closed tab again.
fn reopen_tab(app: &Rc<App>) {
    loop {
        let path = app.panes.closed.borrow_mut().pop();
        let Some(path) = path else { return };
        if path.is_file() {
            return open_path(app, &path);
        }
    }
}

/// The rows of the menu of tab `at` in the focused pane. Media's tabs can't be doubled and have no link.
fn tab_menu(app: &Rc<App>, at: usize) -> Vec<ui::MenuItem> {
    let desk = &app.panes.desk;
    let pinned = desk
        .view(|tabs| {
            let has_tab = |t: &&PageTab| Route::from_route(t.history.current()).has_tab();
            let tabs = tabs.pages.iter().filter(has_tab);
            tabs.map(|t| t.pinned).collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let panes = desk
        .workspaces()
        .active_tiles()
        .map_or(1, TileLayout::group_count);
    let rows = StripMenu {
        noun: "tab",
        pinned: &pinned,
        index: at,
        reopen_shortcut: rimelight_keymap::current().text("media.reopen-tab"),
        reopen_enabled: !app.panes.closed.borrow().is_empty(),
        rename: false,
        split: Some(panes < GROUP_CAP),
        compact: false,
    }
    .rows();
    rows.into_iter()
        .filter(|row| !matches!(row.id, "duplicate" | "copy_link"))
        .map(|row| ui::MenuItem {
            id: row.id.into(),
            kind: if row.separator {
                ui::MenuItemKind::Separator
            } else {
                ui::MenuItemKind::Action
            },
            label: row.label.into(),
            icon: Default::default(),
            mark: UiPalette::None,
            shortcut: row.shortcut.into(),
            kbds: Default::default(),
            value: Default::default(),
            group: Default::default(),
            description: Default::default(),
            open: false,
            color: UiPalette::None,
            checked: ui::CheckState::Unchecked,
            disabled: !row.enabled,
            slot: Default::default(),
            parent: Default::default(),
            href: Default::default(),
            target: Default::default(),
        })
        .collect()
}

/// Runs a pick of the tab menu on tab `at` of the focused pane. The closes leave pinned tabs, except a plain Close.
fn pick_tab_menu(app: &Rc<App>, at: usize, id: &str) {
    let desk = &app.panes.desk;
    let Some(pane) = desk.focused_group() else {
        return;
    };
    let tabs = app.panes.tabs_of(pane);
    let pinned = desk.view(|tabs| tabs.pinned_count()).unwrap_or(0);
    let close = |doomed: &dyn Fn(usize) -> bool| {
        let pages = tabs.iter().enumerate();
        let pages = pages.filter(|(i, _)| *i >= pinned && doomed(*i));
        close_pages(app, pages.map(|(_, p)| *p).collect());
    };
    match id {
        "close" => close_tab_at(app, at),
        "close_others" => close(&|i| i != at),
        "close_left" => close(&|i| i < at),
        "close_right" => close(&|i| i > at),
        "close_all" => close(&|_| true),
        "split_right" => split(app, pane, at, Edge::Right),
        "split_down" => split(app, pane, at, Edge::Bottom),
        "pin" => {
            desk.pick_tab_menu(at, "pin");
            sync(app);
        }
        "reopen" => reopen_tab(app),
        _ => {}
    }
}

/// Splits the pane: tab `at` moves to the new one. The only tab of a pane stays, and the new pane opens on Home.
fn split(app: &Rc<App>, pane: GroupId, at: usize, edge: Edge) {
    let moved = (app.panes.tabs_of(pane).len() > 1).then_some((pane, at));
    if let Some(tiles) = app.panes.desk.workspaces_mut().active_tiles_mut() {
        // Refused only when there are as many panes as fit, and the menu's row is off then.
        let _ = tiles.split(pane, edge, moved);
    }
    sync(app);
}

fn close_tab_at(app: &Rc<App>, at: usize) {
    let pane = app.panes.desk.focused_group();
    let page = pane.and_then(|id| app.panes.tabs_of(id).get(at).copied());
    if let Some(page) = page {
        close_pages(app, VecDeque::from([page]));
    }
}

/// Closes the focused tab, after asking about its unsaved changes. A second pane on Home or Files closes.
fn close_front(app: &Rc<App>) {
    let page = front(app);
    let split = app.ui.global::<ui::MediaShell>().get_split();
    if page.has_tab() || split {
        close_pages(app, VecDeque::from([page]));
    }
}

/// The place in the page area of a tab drag, for the shared drop rules, which take a strip at the top of every pane. With
/// one pane the strip is in the top row instead (`strip` is the pointer in it), so the pane's whole body is scaled to
/// what is under such a strip.
fn drag_point(app: &Rc<App>, strip: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    if app.ui.global::<ui::MediaShell>().get_split() {
        return area;
    }
    if (0.0..STRIP_HEIGHT).contains(&strip.1) {
        return (strip.0, STRIP_HEIGHT / 2.0);
    }
    if area.1 < 0.0 {
        return (-1.0, -1.0);
    }
    let height = app.panes.height.get().max(1.0);
    let body = (height - STRIP_HEIGHT).max(1.0);
    (area.0, STRIP_HEIGHT + area.1 * body / height)
}

/// Draws the preview of a tab drag. A pointer move calls only this, so nothing is rebuilt under the pointer.
fn sync_drag(app: &Rc<App>, area: (f32, f32)) {
    let drag = app.panes.desk.drag_view();
    let shell = app.ui.global::<ui::Shell>();
    shell.set_drag_group(drag.group);
    shell.set_drag_zone(drag.zone);
    shell.set_drag_mark(drag.mark);
    shell.set_drag_refused(drag.refused);
    shell.set_tile_ghost_visible(drag.label.is_some());
    shell.set_tile_ghost_label(drag.label.unwrap_or_default().into());
    shell.set_tile_ghost_x(area.0);
    shell.set_tile_ghost_y(area.1);
    shell.set_tile_ghost_refused(drag.ghost_refused);
}

fn wire_panes(app: &Rc<App>) {
    let shell = app.ui.global::<ui::MediaShell>();
    shell.set_panes(app.panes.rows.clone().into());
    shell.on_pane_pressed(|kind, slot| {
        with_app(|a| focus_page(a, Route::from_route(&format!("/{kind}/{slot}"))));
    });
    shell.on_pane_focused(|pane| {
        with_app(|a| {
            focus_pane(a, pane);
        })
    });
    shell.on_tab_activated(|pane, at| {
        with_app(|a| {
            if focus_pane(a, pane) && a.panes.desk.select(at.max(0) as usize) {
                sync(a);
            }
        })
    });
    shell.on_tab_closed(|pane, at| {
        with_app(|a| {
            let id = GroupId(pane.max(0) as u32);
            if let Some(page) = a.panes.tabs_of(id).get(at.max(0) as usize) {
                close_pages(a, VecDeque::from([*page]));
            }
        })
    });
    shell.on_tab_menu_requested(|pane, at| {
        with_app(|a| {
            if focus_pane(a, pane) {
                let rows = tab_menu(a, at.max(0) as usize);
                let shell = a.ui.global::<ui::MediaShell>();
                shell.set_tab_menu(ModelRc::new(VecModel::from(rows)));
            }
        })
    });
    shell.on_tab_menu_picked(|at, id| {
        with_app(|a| pick_tab_menu(a, at.max(0) as usize, &id));
    });
    shell.on_tab_drag_moved(|pane, at, sx, sy, x, y| {
        with_app(|a| {
            let (px, py) = drag_point(a, (sx, sy), (x, y));
            let id = GroupId(pane.max(0) as u32);
            if a.panes.desk.tile_drag_moved(id, at.max(0) as usize, px, py) {
                sync_drag(a, (x, y));
            }
        })
    });
    shell.on_tab_drag_dropped(|sx, sy, x, y| {
        with_app(|a| {
            let (px, py) = drag_point(a, (sx, sy), (x, y));
            a.panes.desk.tile_drag_dropped(px, py);
            sync_drag(a, (x, y));
            sync(a);
        })
    });
    // The page area and the bars between the panes are the shared `TileArea`'s.
    let tiles = app.ui.global::<ui::Shell>();
    tiles.set_tile_handles(app.panes.handles.clone().into());
    tiles.on_tile_area_resized(|w, h| {
        with_app(|a| {
            a.panes.desk.set_area(w, h);
            a.panes.height.set(h);
            sync(a);
        })
    });
    tiles.on_tile_handle_dragged(|at, x, y| {
        with_app(|a| {
            if a.panes.desk.drag_handle(at.max(0) as usize, x, y) {
                sync(a);
            }
        })
    });
}

/// The picture with the focus, when a picture has it.
pub fn front_pic(app: &Rc<App>) -> Option<viewer::Pic> {
    match front(app) {
        Route::Image(slot) => viewer::pic(app, slot),
        _ => None,
    }
}

/// The song or video with the focus, when one has it.
pub fn front_play(app: &Rc<App>) -> Option<mediactl::Play> {
    match front(app) {
        Route::Player(slot) => mediactl::play(app, slot),
        _ => None,
    }
}

/// The text file with the focus, when one has it.
fn front_doc(app: &Rc<App>) -> Option<textctl::Doc> {
    match front(app) {
        Route::Text(slot) => textctl::text_doc(app, slot),
        _ => None,
    }
}

/// The file of the page with the focus.
fn front_file(app: &Rc<App>) -> Option<PathBuf> {
    match front(app) {
        Route::Image(_) => front_pic(app)?.view.borrow().path.clone(),
        Route::Player(_) => front_play(app)?.media.borrow().path.clone(),
        Route::Text(_) => front_doc(app)?.text.borrow().path.clone(),
        _ => None,
    }
}

/// The file to cast: the picture, song or video with the focus, else the song or video that plays, else any that is open.
fn cast_file(app: &Rc<App>) -> Option<PathBuf> {
    let front = front_pic(app)
        .and_then(|p| p.view.borrow().path.clone())
        .or_else(|| front_play(app)?.media.borrow().path.clone());
    let plays = mediactl::plays(app);
    let playing = plays.iter().find(|p| mediactl::is_playing(p));
    let other = || playing.or(plays.first())?.media.borrow().path.clone();
    let picture = || {
        let pics = viewer::pics(app);
        pics.first()?.view.borrow().path.clone()
    };
    front
        .or_else(other)
        .or_else(picture)
        .filter(|p| p.is_file())
}

/// Moves a file to the Recycle Bin, says so, and takes it off the recent files. False when it could not. A handle of ours may
/// still hold the file for a moment, so this tries for about 500 ms.
pub fn recycle(app: &Rc<App>, path: &Path) -> bool {
    let gone = (0..10).any(|tries| {
        if tries > 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        rimelight_platform::recycle(path)
    });
    if !gone {
        toast(
            Tone::Danger,
            "Could not delete it",
            "Is it open in another app?",
        );
        return false;
    }
    toast(
        Tone::Success,
        "Moved to the Recycle Bin",
        files::file_name(path),
    );
    app.recents.borrow_mut().retain(|r| r != path);
    prefs::save_recents(&app.recents.borrow());
    refresh_recents(app);
    true
}

/// Renames a file that a handle of ours may still hold for a moment. Windows answers ERROR_SHARING_VIOLATION (32) while
/// an open handle without FILE_SHARE_DELETE exists, so this retries it every 50 ms for about 500 ms before giving up.
pub fn rename_file(old: &Path, new: &Path) -> std::io::Result<()> {
    const SHARING_VIOLATION: i32 = 32;
    const STEP: Duration = Duration::from_millis(50);
    let mut tries = 0;
    loop {
        match std::fs::rename(old, new) {
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) && tries < 10 => {
                tries += 1;
                std::thread::sleep(STEP);
            }
            other => return other,
        }
    }
}

/// Renames the file of the focused tab (Enter in the title). The extension is kept when the name has none.
pub fn rename_current(app: &Rc<App>, typed: &str) {
    let Some(old) = front_file(app) else {
        let hint = if front_doc(app).is_some() {
            "Save the text first, then rename it."
        } else {
            "Save the picture first, then rename it."
        };
        toast(Tone::Warning, "Can't rename yet", hint);
        return;
    };
    let typed = typed.trim();
    if typed.is_empty() || typed.chars().any(|c| "\\/:*?\"<>|".contains(c)) {
        toast(
            Tone::Warning,
            "That name can't be used",
            "A name can't be empty or contain \\ / : * ? \" < > |",
        );
        return;
    }
    let mut name = typed.to_string();
    if Path::new(&name).extension().is_none()
        && let Some(ext) = old.extension()
    {
        name.push('.');
        name.push_str(&ext.to_string_lossy());
    }
    let Some(dir) = old.parent() else { return };
    let new = dir.join(&name);
    if new == old {
        return;
    }
    if new.exists() {
        toast(
            Tone::Warning,
            "Name already taken",
            format!("{name} is already in this folder."),
        );
        return;
    }
    // A playing file is let go first, so Windows lets it be renamed; it is opened again under the new name.
    let play = front_play(app);
    if let Some(play) = &play {
        play.media.borrow_mut().take_player();
    }
    if let Err(e) = rename_file(&old, &new) {
        toast(Tone::Danger, "Could not rename", format!("{e}"));
        if let Some(play) = play {
            mediactl::open_in(&play, &old);
        }
        return;
    }
    if let Some(play) = play {
        mediactl::open_in(&play, &new);
    } else if let Some(doc) = front_doc(app) {
        textctl::renamed(&doc, &new);
    } else if let Some(pic) = front_pic(app) {
        viewer::renamed(&pic, &new);
    }
    {
        let mut list = app.recents.borrow_mut();
        list.retain(|p| p != &old);
        prefs::push_recent(&mut list, &new);
        prefs::save_recents(&list);
    }
    refresh_recents(app);
    update_title(app);
    toast(Tone::Success, "Renamed", name);
}

/// Shows a toast in the bottom-right stack. `tone` sets its colours, `title` is its short line, and `description` is the
/// detail under it (a file name, the error text); "" for none. Call it on the UI thread.
pub fn toast(tone: Tone, title: impl Into<String>, description: impl Into<String>) {
    let mut toast = Toast::new(tone, title, "Close notification");
    toast.description = description.into();
    announce_toast(toast);
}

/// Restarts into the downloaded update (its "Restart" toast, or nothing when none is waiting). Stops the captures first.
fn apply_update(app: &Rc<App>) {
    let info = app.update.borrow().clone();
    if let (Some(info), Some(updater)) = (info, crate::updater()) {
        capturectl::stop_all_now(app);
        if let Err(e) = updater.apply_now(&info) {
            toast(Tone::Danger, "Could not update", e.to_string());
        }
    }
}

/// The "Update ready" toast: stays until closed, and its action restarts into the update. Announced once per download
/// (check_updates announces only when a new download arrives).
fn announce_update_ready(version: &str) {
    let mut toast = Toast::new(Tone::Info, "Update ready", "Close notification");
    toast.description = format!(
        "Version {version} is downloaded. Restart to use it, or it is applied when you quit."
    );
    toast.dismiss = Dismiss::Never;
    toast.action = Some(("Restart".into(), Box::new(|| with_app(apply_update))));
    announce_toast(toast);
}

/// The toast countdown step, in milliseconds. One timer drives every toast.
const TOAST_TICK_MS: u64 = 100;

/// The toasts the window shows: at most `VISIBLE` at once, newest on top. Each toast's countdown and exit fade are Slint's
/// (the Toaster): Rust gives each one its time and removes it when the Toaster reports it gone. Toasts past the limit wait
/// in arrival order until a shown one leaves.
struct ToastStack {
    model: Rc<VecModel<ToastItem>>,
    waiting: VecDeque<ToastItem>,
    /// The action of each toast that has one, by toast id.
    actions: HashMap<SharedString, Box<dyn FnMut()>>,
    next_id: u64,
}

impl ToastStack {
    /// Adds an announced toast: on top of the stack, or in the waiting line when the stack is full.
    fn announce(&mut self, toast: Toast) {
        let id = SharedString::from(self.next_id.to_string());
        self.next_id += 1;
        let Toast {
            tone,
            title,
            description,
            icon,
            action,
            close_label,
            dismiss,
        } = toast;
        let (action_label, action) = match action {
            Some((label, run)) => (label, Some(run)),
            None => (String::new(), None),
        };
        if let Some(run) = action {
            self.actions.insert(id.clone(), run);
        }
        let item = ToastItem {
            id,
            title: title.into(),
            description: description.into(),
            color: toast_color(tone),
            duration: dismiss.duration_ms(tone) as i32,
            dismissible: true,
            aria_label: close_label.into(),
            icon: icon.unwrap_or_default().into(),
            action_label: action_label.into(),
        };
        if self.model.row_count() < rimelight_ui_kit::toast::VISIBLE {
            self.model.insert(0, item);
        } else {
            self.waiting.push_back(item);
        }
    }

    /// Removes a toast (its exit is done, or its action ran) and brings the next waiting toast onto the stack.
    fn remove(&mut self, id: &SharedString) {
        self.actions.remove(id);
        let shown = (0..self.model.row_count())
            .find(|&i| self.model.row_data(i).is_some_and(|row| row.id == *id));
        if let Some(index) = shown {
            self.model.remove(index);
        }
        while self.model.row_count() < rimelight_ui_kit::toast::VISIBLE {
            let Some(item) = self.waiting.pop_front() else {
                break;
            };
            self.model.insert(0, item);
        }
    }
}

fn wire_toasts(app: &Rc<App>) {
    let stack = Rc::new(RefCell::new(ToastStack {
        model: Rc::new(VecModel::default()),
        waiting: VecDeque::new(),
        actions: HashMap::new(),
        next_id: 0,
    }));
    app.ui
        .set_toasts(ModelRc::new(stack.borrow().model.clone()));
    {
        let stack = stack.clone();
        app.toast_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(TOAST_TICK_MS),
            move || {
                for toast in take_announced() {
                    stack.borrow_mut().announce(toast);
                }
            },
        );
    }
    {
        let stack = stack.clone();
        app.ui.on_toast_action(move |id| {
            // The action is taken out before it runs, so the action may announce toasts itself.
            let action = stack.borrow_mut().actions.remove(&id);
            if let Some(mut run) = action {
                run();
            }
            stack.borrow_mut().remove(&id);
        });
    }
    {
        let stack = stack.clone();
        app.ui.on_toast_close(move |id| {
            stack.borrow_mut().remove(&id);
        });
    }
}

/// The palette colour of a toast's tone. Danger is the error colour.
fn toast_color(tone: Tone) -> UiPalette {
    match tone {
        Tone::Neutral => UiPalette::Neutral,
        Tone::Success => UiPalette::Success,
        Tone::Warning => UiPalette::Warning,
        Tone::Danger => UiPalette::Error,
        Tone::Info => UiPalette::Info,
    }
}

/// Shows and raises the main window.
pub fn show_main(app: &Rc<App>) {
    // The tray copy runs on the software renderer: let the caller finish (open the snip, pick the tab), then hand over.
    if app.background_start.get() {
        schedule_handoff(app);
        return;
    }
    // A window coming from the tray (hidden) opens centred, like a fresh start; a visible one stays where the user put it.
    let was_hidden = !app.ui.window().is_visible();
    if was_hidden {
        rimelight_platform::center_window(&app.ui);
    }
    let _ = app.ui.show();
    use slint::winit_030::{WinitWindowAccessor as _, winit::window::WindowLevel};
    let pinned = app.ui.global::<ui::WindowCtl>().get_pinned();
    app.ui.window().with_winit_window(|w| {
        w.set_minimized(false);
        w.focus_window();
        // A hidden window can lose its level, so the pin the user set is applied again.
        w.set_window_level(if pinned {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
    });
}

pub fn toggle_full_screen(app: &Rc<App>) {
    app.ui.global::<ui::WindowCtl>().invoke_toggle_full_screen();
}

/// F12: flips the pin, as the title bar's Pin button does.
pub fn toggle_pinned(app: &Rc<App>) {
    let window = app.ui.global::<ui::WindowCtl>();
    window.set_pinned(!window.get_pinned());
}

pub fn open_dialog(app: &Rc<App>) {
    let mut all: Vec<&str> = files::IMAGE_EXTS.to_vec();
    all.extend_from_slice(files::VIDEO_EXTS);
    all.extend_from_slice(files::AUDIO_EXTS);
    all.extend_from_slice(files::TEXT_EXTS);
    let picked = rfd::FileDialog::new()
        .set_title("Open")
        .add_filter("Pictures, video, music and text", &all)
        .add_filter("Pictures", files::IMAGE_EXTS)
        .add_filter("Video", files::VIDEO_EXTS)
        .add_filter("Music", files::AUDIO_EXTS)
        .add_filter("Text", files::TEXT_EXTS)
        .add_filter("Everything", &["*"])
        .pick_files();
    if let Some(paths) = picked {
        open_many(app, &paths);
    }
}

/// Opens the files picked together. Pictures share one tab, and the filmstrip shows only those; songs or videos share one tab,
/// as its playlist; any other mix opens each file in a tab of its own. One file browses its folder.
pub fn open_many(app: &Rc<App>, paths: &[PathBuf]) {
    let Some(first) = paths.first() else { return };
    let all = |kinds: &[Kind]| {
        let mut found = paths.iter().map(|p| files::kind_of(p));
        found.all(|kind| kind.is_some_and(|k| kinds.contains(&k)))
    };
    if paths.len() > 1 && all(&[Kind::Image]) {
        viewer::open_set(app, paths);
        remember(app, first);
    } else if paths.len() > 1 && (all(&[Kind::Audio]) || all(&[Kind::Video])) {
        mediactl::open_set(app, paths);
        remember(app, first);
    } else {
        for path in paths {
            open_path(app, path);
        }
    }
}

pub fn open_path(app: &Rc<App>, path: &Path) {
    match files::open_kind(path) {
        Some(Kind::Image) => viewer::open(app, path),
        Some(Kind::Text) => textctl::open(app, path),
        Some(Kind::Video | Kind::Audio) => mediactl::open(app, path),
        None => {
            // Unknown extension: let FFmpeg try it as media.
            if path.is_file() {
                mediactl::open(app, path);
            } else {
                toast(
                    Tone::Warning,
                    "Can't open the file",
                    "That file can't be opened.",
                );
                return;
            }
        }
    }
    remember(app, path);
}

pub fn remember(app: &Rc<App>, path: &Path) {
    {
        let mut list = app.recents.borrow_mut();
        prefs::push_recent(&mut list, path);
        prefs::save_recents(&list);
    }
    refresh_recents(app);
}

/// The type of a recent file, as Home's select names it. A file of no known type was opened as a video.
fn recent_kind(path: &Path) -> &'static str {
    files::kind_of(path).map_or("video", files::kind_name)
}

/// Fills Home's recent files, of the type picked there. Each item's `index` is its place in the full list, which
/// `MediaShell.open-recent` takes.
pub fn refresh_recents(app: &Rc<App>) {
    let shell = app.ui.global::<ui::MediaShell>();
    let picked = shell.get_recents_kind();
    let items: Vec<ui::RecentItem> = app
        .recents
        .borrow()
        .iter()
        .filter(|p| p.exists())
        .enumerate()
        .map(|(i, p)| ui::RecentItem {
            name: files::file_name(p).into(),
            detail: files::folder_name(p).into(),
            kind: recent_kind(p).into(),
            index: i as i32,
        })
        .filter(|r| picked == "all" || r.kind == picked)
        .collect();
    shell.set_recents(ModelRc::new(VecModel::from(items)));
}

/// Recent items shown are the existing ones; map a shown index back to the stored list.
pub fn recent_at(app: &Rc<App>, i: usize) -> Option<PathBuf> {
    app.recents
        .borrow()
        .iter()
        .filter(|p| p.exists())
        .nth(i)
        .cloned()
}

/// A key press on the Media window (MediaShell.key). The keymap chord is looked up in the window's own scope (`media.window`)
/// first, then the current page answers its own keys. While the shortcut list is open it takes every key: only its own
/// chord (Ctrl+?) closes it. Returns true when a key was used; the others go on to the focused control.
fn on_key(app: &Rc<App>, text: &str, ctrl: bool, shift: bool, alt: bool, meta: bool) -> bool {
    // Escape ends a tab drag, and goes on.
    if text == "\u{1b}" && app.panes.desk.tile_drag_cancelled() {
        sync_drag(app, (0.0, 0.0));
    }
    let platform = rimelight_keymap::Platform::current();
    let chord = rimelight_keymap::press_chord(text, ctrl, alt, shift, meta, platform);
    let keymap = rimelight_keymap::current();
    let window_id = keymap.lookup(&[crate::keymap::WINDOW_SCOPE], &chord);
    let shortcuts = app.ui.global::<ui::ShortcutsCtl>();
    if shortcuts.get_open() {
        if window_id == Some("media.show-shortcuts") {
            shortcuts.set_open(false);
        }
        return true;
    }
    let page = app.ui.global::<ui::MediaShell>().get_page();
    if let Some(id) = window_id
        && media_key(app, id, page.as_str(), chord.mods.shift)
    {
        return true;
    }
    if let Some(pic) = front_pic(app) {
        viewer::on_key(&pic, &chord)
    } else if let Some(play) = front_play(app) {
        mediactl::on_key(&play, &chord)
    } else if let Some(doc) = front_doc(app) {
        text_key(&doc, &chord)
    } else {
        page == "files" && filesctl::on_key(app, &chord)
    }
}

/// A key of the window's own scope. Returns false when the key does not run on this page or in this state, so the
/// page's own keys get it (as they always did).
fn media_key(app: &Rc<App>, id: &str, page: &str, shift: bool) -> bool {
    match id {
        "media.open-file" => {
            open_dialog(app);
            true
        }
        "media.new-canvas" => {
            // Ctrl+N on a text file is a new text file; on the other pages it is a new canvas.
            if page == "text" {
                textctl::new_doc(app);
            } else {
                app.ui
                    .global::<ui::MediaShell>()
                    .invoke_new_canvas(1, "".into(), "".into(), false);
            }
            true
        }
        "media.paste-canvas" => {
            // Ctrl+V on Home opens the clipboard picture as a canvas; the other pages paste in their own keys.
            if page != "home" {
                return false;
            }
            viewer::paste_new(app);
            true
        }
        "media.fullscreen" => {
            toggle_full_screen(app);
            true
        }
        "media.pin" => {
            toggle_pinned(app);
            true
        }
        "media.show-shortcuts" => {
            app.ui.global::<ui::ShortcutsCtl>().set_open(true);
            true
        }
        "media.escape" => {
            // Leaves full screen first, then the picture's compare view or mode. Otherwise the key goes on.
            if app.ui.global::<ui::WindowCtl>().get_full_screen() {
                toggle_full_screen(app);
                return true;
            }
            front_pic(app).is_some_and(|pic| viewer::escape(&pic))
        }
        "media.close-tab" => {
            close_front(app);
            true
        }
        "media.reopen-tab" => {
            reopen_tab(app);
            true
        }
        "media.tab" => {
            // Tab and Shift+Tab step through Home, Files and the tabs of the pane, in order, wrapping at the ends. While a
            // text field has the keyboard the keys belong to it: they do nothing here.
            if app.ui.global::<ui::MediaShell>().get_field_focus() {
                return true;
            }
            let mut order = vec![Route::Home, Route::Files];
            if let Some(pane) = app.panes.desk.focused_group() {
                order.extend(app.panes.tabs_of(pane));
            }
            let here = front(app);
            let at = order.iter().position(|p| *p == here).unwrap_or(0);
            let step = if shift { order.len() - 1 } else { 1 };
            show(app, order[(at + step) % order.len()]);
            true
        }
        _ => false,
    }
}

/// The text editor's keys that its text box does not take itself (it takes the letters, and Tab).
fn text_key(app: &textctl::Doc, chord: &rimelight_keymap::Chord) -> bool {
    let d = app.ui.global::<ui::TextDoc>();
    let slot = app.slot as i32;
    let keymap = rimelight_keymap::current();
    match keymap.lookup(&[crate::keymap::TEXT_SCOPE], chord) {
        Some("media.text.save") => d.invoke_save(slot),
        Some("media.text.save-as") => d.invoke_save_as(slot),
        Some("media.text.find") => textctl::toggle_find(app),
        Some("media.text.undo") => d.invoke_undo(slot),
        Some("media.text.redo") => d.invoke_redo(slot),
        _ => return false,
    }
    true
}

/// Checks for an update in the background; `manual` reports "up to date" and failures too.
pub fn check_updates(app: &Rc<App>, manual: bool) {
    // One check at a time; a finished download stays until it is applied.
    static IN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if app.update.borrow().is_some() {
        return;
    }
    if IN_FLIGHT.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if manual {
        app.ui
            .global::<ui::Settings>()
            .set_update_state("Checking for updates…".into());
    }
    std::thread::spawn(move || {
        // None when updates are off (see crate::updater).
        let outcome = crate::updater()
            .map(|updater| updater.check_and_download(&|_: rimelight_update::Step| {}));
        IN_FLIGHT.store(false, std::sync::atomic::Ordering::SeqCst);
        post(move |a| {
            use rimelight_update::Outcome;
            let failed = matches!(outcome, Some(Outcome::Failed(_)));
            // A new download gets the "Update ready" toast; a manual check that finds one does not add a second toast.
            let mut ready = false;
            let text = match outcome {
                None => "Updates are off: this copy isn't installed, or was built without a GitHub repository.".to_string(),
                Some(Outcome::UpToDate) => "Up to date.".to_string(),
                Some(Outcome::Failed(e)) => e,
                Some(Outcome::Ready(info)) => {
                    let v = info.TargetFullRelease.Version.clone();
                    *a.update.borrow_mut() = Some(info);
                    ready = true;
                    announce_update_ready(&v);
                    format!("Version {v} is downloaded. Restart to use it (or it is applied when you quit).")
                }
            };
            a.ui.global::<ui::Settings>()
                .set_update_state(text.clone().into());
            if manual && !ready {
                if failed {
                    toast(Tone::Danger, "Could not check for updates", text);
                } else {
                    toast(Tone::Info, "Updates", text);
                }
            }
        });
    });
}
/// (Re)registers the global Print Screen keys and refreshes their status in Settings.
pub fn start_hotkeys(app: &Rc<App>) {
    app.hotkeys.borrow_mut().take();
    let keys = crate::hotkeys::start(|action| with_app(|a| capturectl::hotkey(a, action)));
    *app.hotkeys.borrow_mut() = keys;
    settingsctl::refresh(app);
}
/// The main window's handle (owner of the print and share dialogs).
pub fn main_hwnd(app: &Rc<App>) -> isize {
    use slint::winit_030::WinitWindowAccessor as _;
    use slint::winit_030::winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    app.ui
        .window()
        .with_winit_window(|w| match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        })
        .unwrap_or(0)
}

/// The window is closing, with nothing left unsaved: empties the tabs, then quits, or hides the window when the app keeps
/// running in the tray.
pub fn finish_close(app: &Rc<App>) {
    clear_all(app);
    if !app.prefs.borrow().background {
        capturectl::stop_all_now(app);
        let _ = slint::quit_event_loop();
    }
    // Going to the tray: a fresh copy on the software renderer takes over, unless something still runs here.
    // The new copy waits for this process to end (--after) before it takes the start lock.
    let me = std::process::id().to_string();
    if !app.background_start.get()
        && !capturectl::busy(app)
        && spawn_self(&["--background", "--takeover", "--after", me.as_str()])
    {
        rimelight_platform::release_start_lock();
        crate::instance::release();
        rimelight_platform::exit_now(0);
    }
    let _ = app.ui.window().hide();
}

/// Closes every tab and frees what they held (the window was closed).
fn clear_all(app: &Rc<App>) {
    for page in open_files(app) {
        drop_page(app, page);
    }
    for page in [Route::Voice, Route::Camera] {
        remove_tab(app, page, None);
    }
    app.panes.closed.borrow_mut().clear();
    if app.ui.global::<ui::WindowCtl>().get_full_screen() {
        toggle_full_screen(app);
    }
    go(app, "home");
}

/// A request from a later start (single instance): a file, a snip, or just the window.
pub fn handle_request(request: crate::instance::Request) {
    use crate::instance::Request;
    with_app(|a| match request {
        Request::Show => {
            show_main(a);
            check_updates(a, false);
        }
        Request::Open(p) => {
            // The file is gathered first. In the tray, the window copy that handoff starts opens it (see queue_open).
            queue_open(a, PathBuf::from(p));
            if !a.background_start.get() {
                show_main(a);
            }
            check_updates(a, false);
        }
        Request::Snip(mode) => capturectl::snip(a, &mode),
        Request::Nothing => {}
    });
}
thread_local! {
    static PENDING_OPENS: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    static OPEN_GEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Explorer starts the app once per file when several are opened together; the starts arrive here a few ms apart. They
/// are gathered until no file has arrived for 400 ms, then opened as one set, so the filmstrip shows just those files.
/// In the tray copy the set is carried to the window copy that handoff starts, which opens it (nothing opens here first).
pub fn queue_open(app: &Rc<App>, path: PathBuf) {
    // Waits until no file has arrived for 400 ms (the copies Explorer starts hand theirs over one by one).
    PENDING_OPENS.with(|p| p.borrow_mut().push(path));
    let ticket = OPEN_GEN.with(|g| {
        g.set(g.get() + 1);
        g.get()
    });
    let app = app.clone();
    slint::Timer::single_shot(std::time::Duration::from_millis(400), move || {
        if OPEN_GEN.with(|g| g.get()) != ticket {
            return;
        }
        let mut paths = PENDING_OPENS.with(|p| std::mem::take(&mut *p.borrow_mut()));
        paths.dedup();
        if app.background_start.get() {
            handoff(&app, paths);
        } else {
            open_many(&app, &paths);
        }
    });
}

thread_local! {
    static HANDOFF_PENDING: Cell<bool> = const { Cell::new(false) };
}

fn schedule_handoff(app: &Rc<App>) {
    if HANDOFF_PENDING.with(|h| h.replace(true)) {
        return;
    }
    let app = app.clone();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || handoff(&app, Vec::new()));
}

/// The tray copy (software renderer, about 22 MB) is asked for its window: a fresh copy on the GPU renderer starts on the
/// same tab, opening the files gathered here (`files`, which take the place of the page's file), and this one exits.
/// Work that can't move (a recording, unsaved text or canvas) keeps this copy and shows its window on the software
/// renderer instead, opening those files here.
fn handoff(app: &Rc<App>, files: Vec<PathBuf>) {
    HANDOFF_PENDING.with(|h| h.set(false));
    // Files are still gathering: the timer that closes their set hands over with them.
    if PENDING_OPENS.with(|p| !p.borrow().is_empty()) {
        return;
    }
    let stay = capturectl::busy(app)
        || textctl::docs(app).iter().any(textctl::is_dirty)
        || viewer::pics(app)
            .iter()
            .any(|p| p.view.borrow().canvas || viewer::unsaved(p));
    let page = app.ui.global::<ui::MediaShell>().get_page().to_string();
    // The page's own file is handed over only when no file was opened: the opened files take precedence.
    let page_file = files.is_empty().then(|| front_file(app)).flatten();
    // The new copy waits for this process to end (--after) before it takes the start lock.
    let mut args = vec![
        "--takeover".to_string(),
        "--after".to_string(),
        std::process::id().to_string(),
        "--page".to_string(),
        page,
    ];
    args.extend(files.iter().map(|f| f.display().to_string()));
    if let Some(f) = page_file {
        args.push(f.display().to_string());
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    if !stay && spawn_self(&refs) {
        rimelight_platform::release_start_lock();
        crate::instance::release();
        rimelight_platform::exit_now(0);
    }
    // Staying (or the new copy didn't start): this copy shows its window and opens the files itself.
    app.background_start.set(false);
    show_main(app);
    open_many(app, &files);
}

/// Starts this exe again with `args`. True when it started.
fn spawn_self(args: &[&str]) -> bool {
    std::env::current_exe()
        .is_ok_and(|exe| std::process::Command::new(exe).args(args).spawn().is_ok())
}

type AskThen = Box<dyn FnOnce(&Rc<App>, i32)>;

thread_local! {
    static ASK: RefCell<Option<AskThen>> = const { RefCell::new(None) };
}

/// Asks a question in the window's own dialog (never a native message box). `then` gets 0 (primary), 1 (secondary) or 2
/// (Cancel). An empty `secondary` shows only the primary button and Cancel.
pub fn ask(
    app: &Rc<App>,
    title: &str,
    name: &str,
    detail: &str,
    primary: &str,
    secondary: &str,
    then: impl FnOnce(&Rc<App>, i32) + 'static,
) {
    ASK.with(|a| *a.borrow_mut() = Some(Box::new(then)));
    let shell = app.ui.global::<ui::MediaShell>();
    shell.set_confirm_title(title.into());
    shell.set_confirm_name(name.into());
    shell.set_confirm_detail(detail.into());
    shell.set_confirm_primary(primary.into());
    shell.set_confirm_secondary(secondary.into());
    shell.set_confirm_serial(shell.get_confirm_serial() + 1);
}

/// Asks whether to save the changes of `name`: `then` gets 0 (Save), 1 (Don't save) or 2 (Cancel).
pub fn ask_to_save(app: &Rc<App>, name: &str, then: impl FnOnce(&Rc<App>, i32) + 'static) {
    ask(
        app,
        "Save changes?",
        name,
        "Your changes will be lost if you don't save them.",
        "Save",
        "Don't save",
        then,
    );
}

/// The answer to the question that is open.
fn take_ask_answer(app: &Rc<App>, choice: i32) {
    if let Some(then) = ASK.with(|a| a.borrow_mut().take()) {
        then(app, choice);
    }
}

thread_local! {
    static DROPPED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
    static HOVERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A file dropped on the window. Winit sends HoveredFile once per file when the drag enters the window, before the drop,
/// so the number of files in the drop is known: when that many have arrived they open together at once, with no wait.
/// If the count never matches (no hover events), a zero-length timer opens whatever has arrived.
pub fn queue_drop(app: &Rc<App>, path: PathBuf) {
    let expected = HOVERED.with(|h| h.get());
    let ready = DROPPED.with(|d| {
        let mut d = d.borrow_mut();
        d.push(path);
        expected == 0 || d.len() >= expected
    });
    if ready {
        flush_drop(app);
        return;
    }
    let app = app.clone();
    slint::Timer::single_shot(std::time::Duration::ZERO, move || flush_drop(&app));
}

fn flush_drop(app: &Rc<App>) {
    HOVERED.with(|h| h.set(0));
    let paths = DROPPED.with(|d| std::mem::take(&mut *d.borrow_mut()));
    if !paths.is_empty() {
        open_many(app, &paths);
    }
}
