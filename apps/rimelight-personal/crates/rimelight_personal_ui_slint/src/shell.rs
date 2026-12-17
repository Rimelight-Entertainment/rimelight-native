//! The app shell's Rust side, on the shared shell models of `rimelight_shell` (the same ones Rimelight Space uses): the tabs, the
//! back and forward history, the tile groups (splits, drags and bars), the workspaces and their saving. It fills the rail (the nav
//! domains), the sidebar (the active domain's rows), the tab menus, the command palette (Ctrl+K), the quick action menu with the
//! quick to-do modal, the theme, zoom, the clock and fullscreen, the toast stack, the route switch, the page glue, and the window's
//! event loop.
//!
//! A route is a nav row (`rimelight_personal_nav::parse`) or one of the shell screens (Profile, Settings, Give Feedback, Report
//! Issue), which open as tabs.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak as RcWeak};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use chrono::{DateTime, Utc};
use drive_ui::SearchHit;
use rimelight_keymap::{Platform, press_chord};
use rimelight_personal_core::provision::version_is_newer;
use rimelight_personal_core::{
    ApiClient, BackendMeta, InstanceConfig, Notification, UserSettingsPatch,
};
use rimelight_personal_feature_focus::Stretch;
use rimelight_personal_nav::{Domain, Entry, crumbs, domain_for_route, parse, title_for};
use rimelight_shell::routes::Routes;
use rimelight_shell::tabs::{PageTab, PageTabs, StripMenu, TabMenuRow, action, reopen_shortcut};
use rimelight_shell::tile_drop::{self, Hit, Plan, Zone};
use rimelight_shell::tiles::{
    Edge, GROUP_CAP, GroupId, GroupRect, HandleRect, Orientation, TileLayout,
};
use rimelight_shell::window_close::{CloseAction, CloseInputs, close_action};
use rimelight_shell::workspace::{FileStore, MemoryStore, Saver, Store, Workspaces, startup};
use rimelight_ui_kit::theme::Mode;
use rimelight_ui_kit::toast::{Record, Toast, ToastQueue, Tone, sync_model, take_announced};
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use slint::winit_030::{WinitWindowAccessor, winit::window::WindowLevel};
use slint::{
    CloseRequestResponse, ComponentHandle as _, Model as _, ModelRc, SharedString, Timer,
    TimerMode, VecModel,
};
use tasks_ui::{QuickTodoController, QuickTodoView};

use crate::CanvasListState;
use crate::generated::{
    AppWindow, BreadcrumbItem, CheckState, FocusState, Icons, MenuItem, MenuItemKind, MenuNav,
    NotebookRouteState, NotificationRow, OverviewState, PaletteRow, QuickCategory, QuickItem,
    RailItem, Session, SidebarItem, SidebarKind, TabItem, TileGroup, TileHandle, ToastItem,
    ToastTone, TodosState, TrayAction, UiPalette,
};
use crate::pages::{
    admin, finances, focus, habits, health, housing, inbox, music, notebooks, notes, overview,
    profile, projects, settings, storage, todos, watchlist,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::platform::FileDrops;
use crate::{session, theme};
use canvas_ui::list::{self as canvas_list, CanvasList};
use canvas_ui::page::{self as canvas_page, CanvasPage};
use rimelight_personal_core::BearerSource;
use space_client::api::ApiClient as CanvasApiClient;
use space_client::error::ClientError;
use space_client::session_store::{SessionStore, StoredSession};
use space_page_kit::page_data::{DataCell, DataSource};
use space_proto::auth::CurrentUser;

/// The countdown step of the toast timer, in milliseconds. One timer drives every toast.
const TICK_MS: u64 = 100;

/// The width of a bar between two tile groups, in logical pixels.
const TILE_HANDLE: f32 = 6.0;

/// How long after the last change the workspaces are saved: one second, so a burst of changes writes once.
const SAVE_DELAY: Duration = Duration::from_secs(1);

/// The folder the workspaces are saved in, under the app data folder (`workspaces.txt` inside it). Personal's own folder.
pub(crate) const APP_FOLDER: &str = "rimelight-personal";

/// The scheme of a page's copied link: `rimelight-personal://` and the route without its leading slash (Personal is self-hosted,
/// so it has no web address; the desktop app opens the link as its start page, see `route_from_link`).
const LINK_SCHEME: &str = "rimelight-personal://";

/// The link of `route`, as Copy link writes it: `rimelight-personal://finances/bills` for `/finances/bills`.
pub fn link_for(route: &str) -> String {
    format!("{LINK_SCHEME}{}", route.trim_matches('/'))
}

/// The route a link opens: `/finances/bills` for `rimelight-personal://finances/bills`. `None` when `link` is not a Personal link.
pub fn route_from_link(link: &str) -> Option<String> {
    let rest = link.strip_prefix(LINK_SCHEME)?;
    Some(format!("/{}", rest.trim_matches('/')))
}

/// The first domains of the rail are the phone's tabs; the rest sit under More (see `Domain::ALL`).
const PHONE_TABS: usize = 4;

/// The shell screens, which open as tabs: their route, title and Lucide icon. Their pages are mounted by a later step.
const SHELL_PAGES: [(&str, &str, &str); 4] = [
    ("/profile", "Profile", "user"),
    ("/settings", "Settings", "settings"),
    ("/feedback", "Give Feedback", "message-square"),
    ("/report", "Report Issue", "flag"),
];

/// The shell screen at `route`, with its title and icon.
fn shell_page(route: &str) -> Option<(&'static str, &'static str)> {
    SHELL_PAGES
        .iter()
        .find(|(path, _, _)| *path == route)
        .map(|(_, title, icon)| (*title, *icon))
}

/// The canonical route for `path`: a nav row (see `parse`) or a shell screen. `None` for any other path.
fn canonical(path: &str) -> Option<&'static str> {
    parse(path).or_else(|| {
        SHELL_PAGES
            .iter()
            .find(|(route, _, _)| *route == path)
            .map(|(route, _, _)| *route)
    })
}

/// The route `path` opens: a nav row or a shell screen (see `canonical`), or a canvas, which keeps its id (`/canvas/{id}`).
fn open_path(path: &str) -> Option<String> {
    if let Some(id) = canvas_page::canvas_id_of(path) {
        return Some(canvas_list::canvas_route(None, &id));
    }
    canonical(path).map(str::to_owned)
}

thread_local! {
    /// The names of the canvases the canvas page has loaded or renamed, by canvas id (lower case). A canvas tab shows its name.
    static CANVAS_NAMES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// The page title of `route`: the shell screen's title, or the nav row's label. `None` for a route with no page.
fn title_of(route: &str) -> Option<&'static str> {
    if canvas_page::canvas_id_of(route).is_some() {
        return Some("Canvas");
    }
    match shell_page(route) {
        Some((title, _)) => Some(title),
        None => parse(route).map(title_for),
    }
}

/// The tab title of `route`: a canvas route shows the canvas's name once the canvas page has announced it, and `title_of`
/// gives every other route its title.
fn page_title_of(route: &str) -> Option<String> {
    if let Some(id) = canvas_page::canvas_id_of(route) {
        let name = CANVAS_NAMES.with(|names| names.borrow().get(&id).cloned());
        return Some(name.unwrap_or_else(|| "Canvas".to_owned()));
    }
    title_of(route).map(str::to_owned)
}

/// The Lucide icon of `route`: a nav row's icon, or the shell screen's. "file" for a route with no icon.
fn icon_of(route: &str) -> &'static str {
    if canvas_page::canvas_id_of(route).is_some() || route == "/canvas" {
        return "presentation";
    }
    if let Some((_, icon)) = shell_page(route) {
        return icon;
    }
    Domain::ALL
        .iter()
        .flat_map(|domain| domain.rows())
        .find(|row| row.route == route)
        .map_or("file", |row| row.icon)
}

/// The breadcrumbs of `route`: its domain and its page (Area > Page), or just its title for a shell screen.
fn crumbs_of(route: &str) -> Vec<&'static str> {
    match shell_page(route) {
        Some((title, _)) => vec![title],
        None => crumbs(route),
    }
}

/// The routes of the shell, as the shared models see them: the areas are the nav domains.
#[derive(Clone, Copy, Default, Debug)]
pub struct PersonalRoutes;

impl Routes for PersonalRoutes {
    type Area = Domain;
    const HOME_ROUTE: &'static str = "/";
    const HOME_AREA: Domain = Domain::Home;

    fn title(route: &str) -> Option<String> {
        page_title_of(route)
    }

    fn area_id(area: Domain) -> &'static str {
        match area {
            Domain::Home => "home",
            Domain::Finances => "finances",
            Domain::Projects => "projects",
            Domain::Housing => "housing",
            Domain::Health => "health",
            Domain::Music => "music",
            Domain::Watchlist => "watchlist",
            Domain::Admin => "admin",
        }
    }

    fn area_from_id(id: &str) -> Option<Domain> {
        Domain::ALL
            .into_iter()
            .find(|&domain| Self::area_id(domain) == id)
    }
}

/// The session store of the canvas page data. The API client sends the Access token itself (its header hook), so the store
/// answers `token()` with the same credential, or an empty one on the web, where the browser sends the Cloudflare cookie.
struct PersonalSession {
    bearer: Arc<dyn BearerSource>,
}

impl SessionStore for PersonalSession {
    fn save(&self, _session: &StoredSession) -> Result<(), ClientError> {
        Ok(())
    }

    fn load(&self) -> Result<Option<StoredSession>, ClientError> {
        let token = self
            .bearer
            .credential()
            .map(|h| h.value)
            .unwrap_or_default();
        Ok(Some(StoredSession {
            session_token: token,
            expires_at: String::new(),
            user: CurrentUser {
                id: String::new(),
                email: String::new(),
                display_name: String::new(),
                auth0_sub: None,
            },
        }))
    }

    fn clear(&self) -> Result<(), ClientError> {
        Ok(())
    }
}

/// The strip item of a page tab.
fn tab_item(tab: &PageTab) -> TabItem {
    TabItem {
        label: tab.title.as_str().into(),
        short_label: short_label(&tab.title),
        pinned: tab.pinned,
    }
}

/// The letter a pinned tab draws: the first character of its title, in capitals.
fn short_label(title: &str) -> SharedString {
    title
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_default()
        .into()
}

/// Puts `rows` into a strip's model. A model of the same length is updated row by row, so the strip elements that draw its
/// rows stay alive and keep the grab of a drag in progress. A different length resets the model.
fn replace_rows<T: Clone + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() == rows.len() {
        for (at, row) in rows.into_iter().enumerate() {
            model.set_row_data(at, row);
        }
    } else {
        model.set_vec(rows);
    }
}

/// The strip menu rows as the window shows them (`open-tab-menu`, `open-workspace-menu`, `share-items`, `page-menu-items`).
fn tab_menu_items(rows: &[TabMenuRow]) -> ModelRc<MenuItem> {
    let items: Vec<MenuItem> = rows
        .iter()
        .map(|row| MenuItem {
            id: row.id.into(),
            kind: if row.separator {
                MenuItemKind::Separator
            } else {
                MenuItemKind::Action
            },
            label: row.label.as_str().into(),
            icon: Default::default(),
            mark: UiPalette::None,
            shortcut: row.shortcut.as_str().into(),
            kbds: Default::default(),
            value: Default::default(),
            group: Default::default(),
            description: Default::default(),
            open: false,
            color: UiPalette::None,
            checked: CheckState::Unchecked,
            disabled: !row.enabled,
            slot: Default::default(),
            parent: Default::default(),
            href: Default::default(),
            target: Default::default(),
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// The Share menu's rows: a copy of the page's link.
fn share_rows() -> Vec<TabMenuRow> {
    vec![action("copy_link", "Copy link", true)]
}

/// The page overflow menu's rows: open the page in a new tab.
fn page_menu_rows() -> Vec<TabMenuRow> {
    vec![
        action("open_new_tab", "Open in new tab", true),
        action("duplicate", "Duplicate tab", true),
    ]
}

/// The drop overlay of group `group` while a tile drag is over it: `(zone, strip mark, refused)`. The zone codes are those of
/// `TileGroup.drop-zone` (0 none, 1 left, 2 right, 3 top, 4 bottom, 5 centre).
fn drop_view(drag: Option<&TileDrag>, group: GroupId) -> (i32, i32, bool) {
    let Some(drag) = drag else {
        return (0, -1, false);
    };
    let Some(hit) = drag.hit else {
        return (0, -1, false);
    };
    if hit.group != group || drag.plan == Plan::Nothing {
        return (0, -1, false);
    }
    let refused = drag.plan == Plan::Refused;
    match hit.zone {
        Zone::Edge(edge) => (edge_code(edge), -1, refused),
        Zone::Centre => (5, -1, refused),
        Zone::Strip(_) => match drag.plan {
            Plan::Move {
                mark: Some(mark), ..
            } => (0, mark as i32, false),
            _ => (0, -1, false),
        },
    }
}

/// The `TileGroup.drop-zone` code of an edge.
fn edge_code(edge: Edge) -> i32 {
    match edge {
        Edge::Left => 1,
        Edge::Right => 2,
        Edge::Top => 3,
        Edge::Bottom => 4,
    }
}

/// A page tab drag in progress (T2b): the dragged tab, its label, the pointer in page area px, and what a drop there would do.
struct TileDrag {
    source: GroupId,
    index: usize,
    label: String,
    x: f32,
    y: f32,
    hit: Option<Hit>,
    plan: Plan,
}

/// The tabs, the groups and the workspaces, bound to the window's models. Every change ends in [`Tabs::sync`] (which also saves
/// the workspaces, a second after the last change).
pub struct Tabs {
    ui: slint::Weak<AppWindow>,
    workspaces: RefCell<Workspaces<PersonalRoutes>>,
    /// The focused group's page tab strip (`open-tabs`).
    open: Rc<VecModel<TabItem>>,
    /// The workspace strip (`workspace-tabs`).
    workspace_model: Rc<VecModel<TabItem>>,
    /// The tile groups of the active workspace (`tile-groups`).
    groups: Rc<VecModel<TileGroup>>,
    /// The page tab model of each group, by group id, kept for the life of the group (see `group_tab_model`).
    group_tabs: RefCell<HashMap<i32, Rc<VecModel<TabItem>>>>,
    /// The breadcrumbs model of each group, by group id.
    group_crumbs: RefCell<HashMap<i32, Rc<VecModel<BreadcrumbItem>>>>,
    /// The bars between the groups (`tile-handles`).
    bars: Rc<VecModel<TileHandle>>,
    /// The bars of the last layout, in the order of `bars`: a drag finds its split from the path.
    handles: RefCell<Vec<HandleRect>>,
    /// The page area's size in pixels, from the window (`tile-area-resized`). Zero until the window reports it.
    area: Cell<(f32, f32)>,
    /// The page tab drag in progress (T2b), if any.
    drag: RefCell<Option<TileDrag>>,
    /// The workspace tab dragged in the strip, if any (its index), and the insertion mark of that drag (`-1` for none).
    workspace_drag: Cell<Option<usize>>,
    workspace_mark: Cell<i32>,
    /// Writes the workspaces to the store. The debounced save and the exit save both go through it.
    saver: Saver,
    /// The debounce timer: each change restarts it, and it saves [`SAVE_DELAY`] after the last change.
    save_timer: Timer,
    /// This tab list, for the timer's callback (set by `Rc::new_cyclic`, so the timer does not keep it alive).
    me: RcWeak<Tabs>,
}

impl Tabs {
    /// The tab state for `workspaces`, bound to the window's models, that saves through `saver`.
    fn new(ui: &AppWindow, workspaces: Workspaces<PersonalRoutes>, saver: Saver) -> Rc<Self> {
        let open = Rc::new(VecModel::<TabItem>::default());
        let workspace_model = Rc::new(VecModel::<TabItem>::default());
        let groups = Rc::new(VecModel::<TileGroup>::default());
        let bars = Rc::new(VecModel::<TileHandle>::default());
        ui.set_open_tabs(ModelRc::new(open.clone()));
        ui.set_workspace_tabs(ModelRc::new(workspace_model.clone()));
        ui.set_tile_groups(ModelRc::new(groups.clone()));
        ui.set_tile_handles(ModelRc::new(bars.clone()));
        let (mode_share, page_menu) = (
            tab_menu_items(&share_rows()),
            tab_menu_items(&page_menu_rows()),
        );
        ui.set_share_items(mode_share);
        ui.set_page_menu_items(page_menu);
        Rc::new_cyclic(|me| Self {
            ui: ui.as_weak(),
            workspaces: RefCell::new(workspaces),
            open,
            workspace_model,
            groups,
            group_tabs: RefCell::new(HashMap::new()),
            group_crumbs: RefCell::new(HashMap::new()),
            bars,
            handles: RefCell::new(Vec::new()),
            area: Cell::new((0.0, 0.0)),
            drag: RefCell::new(None),
            workspace_drag: Cell::new(None),
            workspace_mark: Cell::new(-1),
            saver,
            save_timer: Timer::default(),
            me: me.clone(),
        })
    }

    /// A change to the workspaces: the debounce timer restarts, so the save runs [`SAVE_DELAY`] after the last change.
    fn schedule_save(&self) {
        let me = self.me.clone();
        self.save_timer
            .start(TimerMode::SingleShot, SAVE_DELAY, move || {
                if let Some(tabs) = me.upgrade() {
                    tabs.save_now();
                }
            });
    }

    /// Saves the workspaces now. A failed write is reported on stderr, and the app keeps running.
    fn save_now(&self) {
        if let Err(error) = self.saver.save(&self.workspaces.borrow()) {
            eprintln!("rimelight: the workspaces were not saved: {error}");
        }
    }

    /// Stops the pending save and saves now. Called on exit.
    fn flush(&self) {
        self.save_timer.stop();
        self.save_now();
    }

    /// Runs `f` on the active workspace's page tabs, then keeps the workspace in shape. `None` when no workspace is open.
    fn edit<T>(&self, f: impl FnOnce(&mut PageTabs<PersonalRoutes>) -> T) -> Option<T> {
        let mut workspaces = self.workspaces.borrow_mut();
        let result = workspaces.active_pages_mut().map(f);
        workspaces.tidy_active();
        result
    }

    /// Opens a blank workspace when none is open, so that a page can open.
    fn ensure_workspace(&self) {
        let mut workspaces = self.workspaces.borrow_mut();
        if workspaces.is_empty() {
            workspaces.new_blank_workspace();
        }
    }

    /// The route of the focused tab, or `None` when no page is open.
    fn active_route(&self) -> Option<String> {
        self.workspaces
            .borrow()
            .active_pages()
            .and_then(|pages| pages.active_route())
    }

    /// Replaces the focused tab's route and pushes it onto that tab's history.
    fn navigate(&self, route: &str, title: &str) {
        self.ensure_workspace();
        self.edit(|pages| pages.navigate(route, title));
    }

    /// Activates the tab showing `route`, opening it first when it is not open.
    fn open(&self, route: &str, title: &str) {
        self.ensure_workspace();
        self.edit(|pages| pages.open(route, title));
    }

    /// Opens `route` in a new tab, which becomes the focused one.
    fn open_new_tab(&self, route: &str, title: &str) {
        self.ensure_workspace();
        self.edit(|pages| pages.open_new_tab(route, title));
    }

    /// Moves the focused tab back one history step. Returns the route, or `None` when there is nothing to go back to.
    fn back(&self) -> Option<String> {
        self.edit(|pages| pages.back()).flatten()
    }

    /// Moves the focused tab forward one history step. Returns the route, or `None` when there is nothing to go to.
    fn forward(&self) -> Option<String> {
        self.edit(|pages| pages.forward()).flatten()
    }

    /// Makes tab `index` active. Returns false when there is no such tab.
    fn select(&self, index: usize) -> bool {
        self.edit(|pages| pages.select(index)).unwrap_or(false)
    }

    /// Closes tab `index`. Returns false when there is no such tab.
    fn close(&self, index: usize) -> bool {
        self.edit(|pages| pages.close(index)).unwrap_or(false)
    }

    /// Reopens the last closed tab. Returns false when the closed stack is empty.
    fn reopen_tab(&self) -> bool {
        self.edit(|pages| pages.reopen()).flatten().is_some()
    }

    /// Splits the focused group on `edge`, moving tab `index` of it into the new group. Returns false when the split is refused.
    fn split(&self, index: usize, edge: Edge) -> bool {
        let mut workspaces = self.workspaces.borrow_mut();
        let done = workspaces.active_tiles_mut().is_some_and(|tiles| {
            let group = tiles.focused_group();
            tiles.split(group, edge, Some((group, index))).is_ok()
        });
        workspaces.tidy_active();
        done
    }

    /// Focuses tile group `id` of the active workspace. Returns false when there is no such group.
    fn focus(&self, id: u32) -> bool {
        self.workspaces
            .borrow_mut()
            .active_tiles_mut()
            .is_some_and(|tiles| tiles.focus(GroupId(id)))
    }

    /// Makes workspace `index` active. Returns false when there is no such workspace.
    fn activate_workspace(&self, index: usize) -> bool {
        self.workspaces.borrow_mut().activate(index)
    }

    /// Closes workspace `index`. Returns false when there is no such workspace.
    fn close_workspace(&self, index: usize) -> bool {
        self.workspaces.borrow_mut().close(index)
    }

    /// Opens a workspace on Home and makes it active. Returns false when the workspaces are full.
    fn new_workspace(&self) -> bool {
        self.workspaces.borrow_mut().new_workspace().is_some()
    }

    /// Reopens the last closed workspace. Returns false when the closed stack is empty.
    fn reopen_workspace(&self) -> bool {
        self.workspaces.borrow_mut().reopen().is_some()
    }

    /// The index of the active workspace, or `None` when none is open.
    fn active_workspace(&self) -> Option<usize> {
        self.workspaces.borrow().active()
    }

    /// The route of the active page of workspace `index`, or `None`.
    fn workspace_route(&self, index: usize) -> Option<String> {
        self.workspaces
            .borrow()
            .get(index)
            .and_then(|workspace| workspace.active_route())
    }

    /// The workspace menu rows for workspace `index`. `compact` is the phone sheet's shorter menu.
    fn workspace_menu_rows(&self, index: usize, compact: bool) -> Vec<TabMenuRow> {
        let workspaces = self.workspaces.borrow();
        let pinned = workspaces.pinned_flags();
        StripMenu {
            noun: "workspace",
            pinned: &pinned,
            index,
            reopen_shortcut: reopen_shortcut("W"),
            reopen_enabled: workspaces.closed_len() > 0,
            rename: true,
            split: None,
            compact,
        }
        .rows()
    }

    /// The split rows of a page tab menu: enabled when the focused group has two tabs and the layout is below its cap. A phone
    /// has no split rows (it keeps one group).
    fn split_rows(&self, phone: bool) -> Option<bool> {
        if phone {
            return None;
        }
        let workspaces = self.workspaces.borrow();
        let groups = workspaces.active_tiles().map_or(0, TileLayout::group_count);
        let tabs = workspaces
            .active_pages()
            .map_or(0, |pages| pages.pages.len());
        Some(groups < GROUP_CAP && tabs >= 2)
    }

    /// The page tab menu rows for tab `index` of the focused group.
    fn tab_rows(&self, phone: bool, index: usize) -> Vec<TabMenuRow> {
        let split = self.split_rows(phone);
        self.edit(|pages| pages.tab_menu_rows(index, split))
            .unwrap_or_default()
    }

    /// The group's page tab model: the same instance for the life of the group, so a sync only replaces its rows.
    fn group_tab_model(&self, id: i32) -> Rc<VecModel<TabItem>> {
        self.group_tabs
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| Rc::new(VecModel::default()))
            .clone()
    }

    /// The group's breadcrumbs model, kept for the life of the group like [`Tabs::group_tab_model`].
    fn group_crumb_model(&self, id: i32) -> Rc<VecModel<BreadcrumbItem>> {
        self.group_crumbs
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| Rc::new(VecModel::default()))
            .clone()
    }

    /// Records the page area's size, from the window. The caller syncs.
    fn set_area(&self, width: f32, height: f32) {
        self.area.set((width, height));
    }

    /// Moves the split behind handle `index` of the last layout so that its bar sits at the pointer (`x`, `y` in page area px).
    fn drag_handle(&self, index: usize, x: f32, y: f32) -> bool {
        let Some(handle) = self.handles.borrow().get(index).cloned() else {
            return false;
        };
        let (width, height) = self.area.get();
        let mut workspaces = self.workspaces.borrow_mut();
        let Some(tiles) = workspaces.active_tiles_mut() else {
            return false;
        };
        let Some((orientation, origin, length)) =
            tiles.split_extent(&handle.path, width, height, TILE_HANDLE)
        else {
            return false;
        };
        let usable = length - TILE_HANDLE;
        if usable <= 0.0 {
            return false;
        }
        let pointer = match orientation {
            Orientation::Horizontal => x,
            Orientation::Vertical => y,
        };
        let ratio = (pointer - origin - TILE_HANDLE / 2.0) / usable;
        tiles.set_ratio(&handle.path, ratio)
    }

    /// A page tab of group `source` was dragged to page area point (`x`, `y`) (T2b). The first move starts the drag; every move
    /// works out what a drop there would do. Returns false when there is no such tab.
    fn tile_drag_moved(&self, source: u32, index: usize, x: f32, y: f32) -> bool {
        let source = GroupId(source);
        let (label, hit, plan) = {
            let workspaces = self.workspaces.borrow();
            let Some(tiles) = workspaces.active_tiles() else {
                return false;
            };
            let Some(label) = tiles
                .group(source)
                .and_then(|group| group.tabs().pages.get(index))
                .map(|page| page.title.clone())
            else {
                return false;
            };
            let (width, height) = self.area.get();
            let groups = tile_drop::drop_groups(tiles, width, height, TILE_HANDLE);
            let hit = tile_drop::hit_test(&groups, x, y);
            (label, hit, tile_drop::plan(tiles, source, index, hit))
        };
        let mut drag = self.drag.borrow_mut();
        let label = drag.as_ref().map_or(label, |running| running.label.clone());
        *drag = Some(TileDrag {
            source,
            index,
            label,
            x,
            y,
            hit,
            plan,
        });
        true
    }

    /// The tile drag ends at page area point (`x`, `y`) (T2b): the drop runs its plan (a split, or a move into a strip or the
    /// centre of a group), and an emptied source group closes. Returns whether a tab moved.
    fn tile_drag_dropped(&self, x: f32, y: f32) -> bool {
        let Some(drag) = self.drag.borrow_mut().take() else {
            return false;
        };
        let mut workspaces = self.workspaces.borrow_mut();
        let (width, height) = self.area.get();
        let Some(tiles) = workspaces.active_tiles_mut() else {
            return false;
        };
        let groups = tile_drop::drop_groups(tiles, width, height, TILE_HANDLE);
        let hit = tile_drop::hit_test(&groups, x, y);
        let done = match tile_drop::plan(tiles, drag.source, drag.index, hit) {
            Plan::Split { group, edge } => tiles
                .split(group, edge, Some((drag.source, drag.index)))
                .is_ok(),
            Plan::Move { group, to, .. } => {
                tiles.move_tab(drag.source, drag.index, group, to).is_ok()
            }
            Plan::Nothing | Plan::Refused => false,
        };
        workspaces.tidy_active();
        done
    }

    /// Ends a tile drag without a drop (Escape). Returns whether a drag was running.
    fn tile_drag_cancelled(&self) -> bool {
        self.drag.borrow_mut().take().is_some()
    }

    /// A workspace tab was dragged in the strip to strip x `x` (T2b). Returns false when `index` is not a workspace.
    fn workspace_drag_moved(&self, index: usize, x: f32) -> bool {
        let pinned = self.workspaces.borrow().pinned_flags();
        let slot = tile_drop::insertion_slot(&pinned, x);
        let Some((_, mark)) = tile_drop::reorder(&pinned, index, slot) else {
            return false;
        };
        self.workspace_drag.set(Some(index));
        self.workspace_mark.set(mark.map_or(-1, |at| at as i32));
        true
    }

    /// Drops the dragged workspace tab at strip x `x`, in the pinned rules (T2b). Returns whether the order changed.
    fn workspace_drag_dropped(&self, x: f32) -> bool {
        let Some(from) = self.workspace_drag.take() else {
            return false;
        };
        self.workspace_mark.set(-1);
        let mut workspaces = self.workspaces.borrow_mut();
        let pinned = workspaces.pinned_flags();
        let slot = tile_drop::insertion_slot(&pinned, x);
        match tile_drop::reorder(&pinned, from, slot) {
            Some((to, Some(_))) => workspaces.move_workspace(from, to),
            _ => false,
        }
    }

    /// Runs a change to the workspaces, then returns what `change` returned. The caller shows the active tab afterwards.
    fn change_workspaces(
        &self,
        change: impl FnOnce(&mut Workspaces<PersonalRoutes>) -> bool,
    ) -> bool {
        change(&mut self.workspaces.borrow_mut())
    }

    /// The drag preview (ghost, overlay, strip mark) as root properties. A pointer move during a drag calls only this, never
    /// `sync`: the `tile-groups` model stays untouched, so no repeater item is rebuilt under the pointer.
    fn sync_drag(&self, ui: &AppWindow) {
        let drag = self.drag.borrow();
        let (group, zone, mark, refused) = drag
            .as_ref()
            .and_then(|d| d.hit.map(|hit| (hit.group, drop_view(Some(d), hit.group))))
            .map_or((-1, 0, -1, false), |(group, (zone, mark, refused))| {
                (group.0 as i32, zone, mark, refused)
            });
        ui.set_drag_group(group);
        ui.set_drag_zone(zone);
        ui.set_drag_mark(mark);
        ui.set_drag_refused(refused);
        ui.set_tile_ghost_visible(drag.is_some());
        ui.set_tile_ghost_label(drag.as_ref().map_or("", |d| d.label.as_str()).into());
        ui.set_tile_ghost_x(drag.as_ref().map_or(0.0, |d| d.x));
        ui.set_tile_ghost_y(drag.as_ref().map_or(0.0, |d| d.y));
        ui.set_tile_ghost_refused(drag.as_ref().is_some_and(|d| d.plan == Plan::Refused));
    }

    /// Brings the window's tab models in line with the workspaces: the tile groups of the active workspace (each with its own
    /// page tab strip and header), the focused group's strip, the workspace strip and the back and forward flags. Every change
    /// ends here, so it is the save's choke point.
    /// Re-reads the page tab titles from the routes (a canvas's name learned on load or rename) and shows them in the strip.
    fn retitle(&self) {
        self.workspaces.borrow_mut().refresh_titles();
        self.sync();
    }

    fn sync(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        self.schedule_save();
        let phone = ui.get_phone();
        let (width, height) = self.area.get();
        let mut groups = Vec::new();
        let mut bars = Vec::new();
        let mut handles = Vec::new();
        let mut focused_rows: Vec<TabItem> = Vec::new();
        let (mut open_active, mut open_pinned) = (0usize, 0usize);
        let drag = self.drag.borrow();
        {
            let workspaces = self.workspaces.borrow();
            if let Some(tiles) = workspaces.active_tiles() {
                let focused = tiles.focused_group();
                // A phone keeps one group, which fills the page area, and has no bars.
                let (rects, found) = if phone {
                    let whole = GroupRect {
                        id: focused,
                        x: 0.0,
                        y: 0.0,
                        w: width.max(0.0),
                        h: height.max(0.0),
                    };
                    (vec![whole], Vec::new())
                } else {
                    tiles.layout_rects(width, height, TILE_HANDLE)
                };
                for rect in rects {
                    let Some(group) = tiles.group(rect.id) else {
                        continue;
                    };
                    let pages = group.tabs();
                    let is_focused = rect.id == focused;
                    let items: Vec<TabItem> = pages.pages.iter().map(tab_item).collect();
                    let tabs_model = self.group_tab_model(rect.id.0 as i32);
                    replace_rows(&tabs_model, items.clone());
                    let route = pages.active_route().unwrap_or_default();
                    let crumbs_model = self.group_crumb_model(rect.id.0 as i32);
                    let crumb_rows: Vec<BreadcrumbItem> = crumbs_of(&route)
                        .into_iter()
                        .map(|label| BreadcrumbItem {
                            label: SharedString::from(label),
                            ..Default::default()
                        })
                        .collect();
                    replace_rows(&crumbs_model, crumb_rows);
                    if is_focused {
                        focused_rows = items;
                        open_active = pages.active;
                        open_pinned = pages.pinned_count();
                    }
                    groups.push(TileGroup {
                        id: rect.id.0 as i32,
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                        focused: is_focused,
                        icon: icon_of(&route).into(),
                        tabs: ModelRc::new(tabs_model),
                        active: pages.active as i32,
                        pinned_count: pages.pinned_count() as i32,
                        title: title_of(&route).unwrap_or_default().into(),
                        route: route.as_str().into(),
                        crumbs: ModelRc::new(crumbs_model),
                        can_share: !route.is_empty(),
                        inspector_available: false,
                    });
                }
                for bar in found {
                    bars.push(TileHandle {
                        x: bar.x,
                        y: bar.y,
                        w: bar.w,
                        h: bar.h,
                        vertical_bar: bar.orientation == Orientation::Horizontal,
                    });
                    handles.push(bar);
                }
            }
        }
        replace_rows(&self.groups, groups);
        // In place when the count is the same: a new model would rebuild the handle under the pointer and drop its grab.
        replace_rows(&self.bars, bars);
        *self.handles.borrow_mut() = handles;
        drop(drag);
        self.sync_drag(&ui);
        self.open.set_vec(focused_rows);
        ui.set_open_active(open_active as i32);
        ui.set_open_pinned_count(open_pinned as i32);
        self.sync_workspaces(&ui);
    }

    /// The workspace strip, its flags, and the back and forward flags of the focused tab.
    fn sync_workspaces(&self, ui: &AppWindow) {
        let workspaces = self.workspaces.borrow();
        let rows: Vec<TabItem> = (0..workspaces.len())
            .map(|at| {
                let name = workspaces.display_name(at).unwrap_or_default();
                TabItem {
                    short_label: short_label(&name),
                    label: name.as_str().into(),
                    pinned: workspaces.get(at).is_some_and(|tab| tab.pinned()),
                }
            })
            .collect();
        replace_rows(&self.workspace_model, rows);
        ui.set_workspace_drop_mark(self.workspace_mark.get());
        ui.set_workspace_active(workspaces.active().map_or(-1, |at| at as i32));
        ui.set_workspace_pinned_count(workspaces.pinned_count() as i32);
        ui.set_workspace_can_add(!workspaces.is_full());
        ui.set_workspace_can_reopen(workspaces.closed_len() > 0);
        ui.set_can_back(
            workspaces
                .active_pages()
                .is_some_and(|pages| pages.can_back()),
        );
        ui.set_can_forward(
            workspaces
                .active_pages()
                .is_some_and(|pages| pages.can_forward()),
        );
    }

    /// Renames workspace `index`. An empty name clears it (the name becomes automatic).
    fn rename_workspace(&self, index: usize, name: &str) -> bool {
        self.workspaces
            .borrow_mut()
            .rename(index, Some(name.to_owned()))
    }
}

/// The link copier: copies a page's link, then shows the toast for the outcome.
#[derive(Clone)]
struct LinkCopier {
    queue: Rc<RefCell<ToastQueue>>,
    toasts: Rc<VecModel<ToastItem>>,
}

impl LinkCopier {
    /// Copies the link of `route` to the clipboard (through the window's writer) and shows the toast.
    fn copy(&self, ui: &AppWindow, route: &str) {
        ui.invoke_copy_text(link_for(route).into());
        let mut queue = self.queue.borrow_mut();
        queue.show(Toast::new(Tone::Success, "Link copied", "Close"));
        sync_toasts(&queue, &self.toasts);
    }
}

/// The page glue of the shell: one value per page, built once when the window opens.
pub struct Shell {
    ui: AppWindow,
    tabs: Rc<Tabs>,
    copier: LinkCopier,
    todos: todos::tasks_glue::TodosPage,
    habits: habits::Habits,
    watchlist: watchlist::Watchlist,
    notes: notes::notes_glue::NotesPage,
    overview: overview::Overview,
    projects: projects::Projects,
    finances: finances::Finances,
    housing: housing::Housing,
    health: health::Health,
    inbox: inbox::Inbox,
    music: music::Music,
    notebooks: notebooks::notebooks_glue::NotebooksPage,
    profile: profile::Profile,
    settings: settings::Settings,
    assets: Rc<storage::Assets>,
    /// The Admin routes: asset tags and the audit log.
    admin: admin::Admin,
    /// The canvas page and the canvas list (packages/canvas_ui), kept alive for the window.
    _canvas: CanvasPage,
    _canvas_lists: CanvasList<AppWindow>,
    /// The Focus card's glue. Kept alive for the window; its timer runs while the window is open.
    _focus: focus::Focus,
    /// The toast countdown. Dropping the timer stops the ticks, so it lives as long as the shell.
    _toasts: Timer,
    /// The status bar clock, once a second. Dropping the timer stops it.
    _clock: Timer,
    /// The window's file drops. The canvas page takes them; the other routes take none.
    #[cfg(not(target_arch = "wasm32"))]
    _drops: FileDrops,
}

impl Shell {
    /// Opens `route` in the focused tab: the route is pushed onto that tab's history, and the page's data loads.
    pub fn navigate(&self, route: &str) {
        let Some(route) = open_path(route) else {
            return;
        };
        self.tabs.navigate(
            &route,
            &page_title_of(&route).unwrap_or_else(|| "Not ported yet".to_owned()),
        );
        self.show_active();
    }

    /// Opens a shell screen as a tab, or activates the tab that shows it.
    fn open_tab(&self, route: &str) {
        // Give Feedback and Report Issue are dialogs over the window, not tabs.
        match route {
            "/feedback" => return self.ui.invoke_open_feedback(),
            "/settings" => {
                self.settings.activate();
                return self.ui.invoke_open_settings();
            }
            "/report" => return self.ui.invoke_open_report(),
            _ => {}
        }
        let Some(route) = open_path(route) else {
            return;
        };
        self.tabs.open(
            &route,
            &page_title_of(&route).unwrap_or_else(|| "Not ported yet".to_owned()),
        );
        self.show_active();
    }

    /// Closes the focused tab (the canvas menu's Close canvas), then shows the tab that becomes focused.
    pub fn close_focused_tab(&self) {
        if let Some(index) = self.tabs.edit(|pages| pages.active)
            && self.tabs.close(index)
        {
            self.show_active();
        }
    }

    /// Opens `route` in a new tab, which becomes the focused one.
    fn open_new_tab(&self, route: &str) {
        let Some(route) = open_path(route) else {
            return;
        };
        self.tabs.open_new_tab(
            &route,
            &page_title_of(&route).unwrap_or_else(|| "Not ported yet".to_owned()),
        );
        self.show_active();
    }

    /// Steps the focused tab back or forward in its history.
    fn back(&self) {
        if self.tabs.back().is_some() {
            self.show_active();
        }
    }

    fn forward(&self) {
        if self.tabs.forward().is_some() {
            self.show_active();
        }
    }

    /// Focuses tile group `group` and makes its tab `index` active.
    fn select_tab(&self, group: i32, index: i32) {
        if let (Ok(group), Ok(index)) = (u32::try_from(group), usize::try_from(index)) {
            self.tabs.focus(group);
            if self.tabs.select(index) {
                self.show_active();
            }
        }
    }

    /// Focuses tile group `group` and closes its tab `index`.
    fn close_tab(&self, group: i32, index: i32) {
        if let (Ok(group), Ok(index)) = (u32::try_from(group), usize::try_from(index)) {
            self.tabs.focus(group);
            if self.tabs.close(index) {
                self.show_active();
            }
        }
    }

    /// Focuses tile group `group` (a click in its page or on its header).
    fn focus_group(&self, group: i32) {
        if let Ok(group) = u32::try_from(group) {
            self.tabs.focus(group);
        }
        self.show_active();
    }

    fn switch_workspace(&self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && self.tabs.activate_workspace(index)
        {
            self.show_active();
        }
    }

    fn close_workspace(&self, index: i32) {
        if let Ok(index) = usize::try_from(index)
            && self.tabs.close_workspace(index)
        {
            self.show_active();
        }
    }

    fn new_workspace(&self) {
        if self.tabs.new_workspace() {
            self.show_active();
        }
    }

    fn reopen_workspace(&self) {
        if self.tabs.reopen_workspace() {
            self.show_active();
        }
    }

    fn reopen_tab(&self) {
        if self.tabs.reopen_tab() {
            self.show_active();
        }
    }

    /// Runs a workspace change, then shows the active workspace.
    fn change_workspaces(&self, change: impl FnOnce(&mut Workspaces<PersonalRoutes>) -> bool) {
        if self.tabs.change_workspaces(change) {
            self.show_active();
        } else {
            self.tabs.sync();
        }
    }

    /// Shows the focused tab's page: the window's route, title, rail and sidebar, then the page's data (`activate`). Then the
    /// window's tab models are brought in line.
    fn show_active(&self) {
        let Some(route) = self.tabs.active_route() else {
            self.ui.set_route("".into());
            self.tabs.sync();
            return;
        };
        // Leaving the music pages flushes the music page's pending saves first.
        if self.ui.get_route().starts_with("/music") && !route.starts_with("/music") {
            self.music.flush();
        }
        show_route(&self.ui, &route);
        self.activate(&route);
        self.tabs.sync();
    }

    /// The tab menu's pick on tab `index` (copy the link, close, close others or the sides, close all, duplicate, split, pin,
    /// reopen). Each one then shows the focused tab.
    fn tab_menu_pick(&self, index: usize, id: &str) {
        match id {
            "copy_link" => {
                if let Some(route) = self.tabs.active_route() {
                    self.copier.copy(&self.ui, &route);
                }
            }
            "close" => {
                if self.tabs.close(index) {
                    self.show_active();
                }
            }
            "close_others" => {
                self.tabs.edit(|pages| pages.close_others(index));
                self.show_active();
            }
            "close_left" => {
                self.tabs.edit(|pages| pages.close_left(index));
                self.show_active();
            }
            "close_right" => {
                self.tabs.edit(|pages| pages.close_right(index));
                self.show_active();
            }
            "close_all" => {
                self.tabs.edit(|pages| pages.close_all());
                self.show_active();
            }
            "duplicate" => {
                if self.tabs.edit(|pages| pages.duplicate(index)) == Some(true) {
                    self.show_active();
                }
            }
            "split_right" => {
                if self.tabs.split(index, Edge::Right) {
                    self.show_active();
                }
            }
            "split_down" => {
                if self.tabs.split(index, Edge::Bottom) {
                    self.show_active();
                }
            }
            "pin" => {
                self.tabs.edit(|pages| {
                    let pinned = pages.pages.get(index).is_some_and(|tab| tab.pinned);
                    pages.set_pinned(index, !pinned)
                });
                self.tabs.sync();
            }
            "reopen" => self.reopen_tab(),
            _ => {}
        }
    }

    /// The workspace menu's pick on workspace `index`. "Rename" opens the rename dialog.
    fn workspace_menu_pick(&self, index: usize, id: &str) {
        match id {
            "copy_link" => {
                if let Some(route) = self.tabs.workspace_route(index) {
                    self.copier.copy(&self.ui, &route);
                }
            }
            "close" => self.change_workspaces(|ws| ws.close(index)),
            "close_others" => self.change_workspaces(|ws| ws.close_others(index)),
            "close_left" => self.change_workspaces(|ws| ws.close_left(index)),
            "close_right" => self.change_workspaces(|ws| ws.close_right(index)),
            "close_all" => self.change_workspaces(|ws| {
                ws.close_all();
                true
            }),
            "duplicate" => self.change_workspaces(|ws| ws.duplicate(index)),
            "pin" => self.change_workspaces(|ws| {
                let pinned = ws.get(index).is_some_and(|tab| tab.pinned());
                ws.set_pinned(index, !pinned)
            }),
            "rename" => {
                let name = self
                    .tabs
                    .workspaces
                    .borrow()
                    .get(index)
                    .and_then(|tab| tab.name())
                    .unwrap_or("")
                    .to_owned();
                self.ui
                    .invoke_open_workspace_rename(index as i32, name.as_str().into());
            }
            "reopen" => self.reopen_workspace(),
            _ => {}
        }
    }

    /// The Share menu's pick: the focused page's link.
    fn share_pick(&self, id: &str) {
        if id == "copy_link"
            && let Some(route) = self.tabs.active_route()
        {
            self.copier.copy(&self.ui, &route);
        }
    }

    /// The page overflow menu's pick: the focused page opens in a new tab, or the focused tab is duplicated.
    fn page_menu_pick(&self, id: &str) {
        match id {
            "open_new_tab" => {
                if let Some(route) = self.tabs.active_route() {
                    self.open_new_tab(&route);
                }
            }
            "duplicate" => {
                let active = self.tabs.edit(|pages| pages.active).unwrap_or(0);
                if self.tabs.edit(|pages| pages.duplicate(active)) == Some(true) {
                    self.show_active();
                }
            }
            _ => {}
        }
    }

    /// The tile group's tab menu rows, filled for the tab right-clicked (Rust focuses the group first).
    fn tab_menu_rows(&self, group: i32, index: i32) -> Vec<TabMenuRow> {
        let Ok(group) = u32::try_from(group) else {
            return Vec::new();
        };
        self.tabs.focus(group);
        let phone = self.ui.get_phone();
        match usize::try_from(index) {
            Ok(index) => self.tabs.tab_rows(phone, index),
            Err(_) => Vec::new(),
        }
    }

    fn activate(&self, route: &str) {
        match route {
            "/" => self.overview.activate(),
            "/tasks" => self.todos.activate(),
            "/notebook" => {
                self.notes.activate();
                self.notebooks.activate();
            }
            "/habits" => self.habits.activate(),
            "/projects" => self.projects.activate(),
            "/assets" => self.assets.activate(),
            "/admin/asset-tags" => self.admin.activate_tags(),
            "/admin/audit" => self.admin.activate_audit(),
            "/profile" => self.profile.activate(),
            "/settings" => self.settings.activate(),
            _ => {}
        }
        if route.starts_with("/watchlist") {
            self.watchlist.activate(route);
        }
        if route.starts_with("/finances") {
            self.finances.activate(route);
        }
        if route.starts_with("/housing") {
            self.housing.activate(route);
        }
        if route.starts_with("/health") {
            self.health.open(route);
            self.health.activate();
        }
        if route.starts_with("/music") {
            self.music.activate(route);
        }
    }

    /// Opens the add form of a quick-action menu item on its page, once the page is shown. The to-do is handled by the
    /// menu itself. The Notebook page's top tab shows the form's kind: Notes for a note, Notebooks for a notebook.
    fn open_add_form(&self, item: &str) {
        match item {
            "email" => self.inbox.compose_new(),
            "note" => {
                self.ui
                    .global::<NotebookRouteState>()
                    .set_tab("notes".into());
                self.notes.open_quick();
            }
            "notebook" => {
                self.ui
                    .global::<NotebookRouteState>()
                    .set_tab("topics".into());
                self.notebooks.open_create();
            }
            "transaction" => self.finances.open_form("expense"),
            "income" => self.finances.open_form("income"),
            "bill" => self.finances.open_form("bill"),
            "wishlist" => self.finances.open_form("plan"),
            "account" => self.finances.open_form("account"),
            "watchlist" => self.watchlist.open_add(&self.ui),
            _ => {}
        }
    }
}

/// One rail item (a nav domain).
fn rail_item(icons: &Icons<'_>, domain: Domain) -> RailItem {
    RailItem {
        label: domain.title().into(),
        icon: icons.invoke_icon_for(domain.icon().into()),
    }
}

/// The rail's items: one per nav domain, in rail order.
fn rail_items(ui: &AppWindow) -> Vec<RailItem> {
    let icons = ui.global::<Icons>();
    Domain::ALL
        .iter()
        .map(|domain| rail_item(&icons, *domain))
        .collect()
}

/// The phone's tabs: the first domains, then More.
fn phone_tab_items(ui: &AppWindow) -> Vec<RailItem> {
    let icons = ui.global::<Icons>();
    let mut tabs: Vec<RailItem> = Domain::ALL
        .iter()
        .take(PHONE_TABS)
        .map(|domain| rail_item(&icons, *domain))
        .collect();
    tabs.push(RailItem {
        label: "More".into(),
        icon: icons.invoke_icon_for("ellipsis".into()),
    });
    tabs
}

/// The domains listed under More on a phone: the rest of the rail.
fn more_items(ui: &AppWindow) -> Vec<RailItem> {
    let icons = ui.global::<Icons>();
    Domain::ALL
        .iter()
        .skip(PHONE_TABS)
        .map(|domain| rail_item(&icons, *domain))
        .collect()
}

/// One sidebar entry of a nav domain: a section heading (drawn muted, always open) or a route row.
fn sidebar_item(icons: &Icons<'_>, entry: &Entry) -> SidebarItem {
    match entry {
        Entry::Heading(title) => SidebarItem {
            label: (*title).into(),
            header: true,
            kind: SidebarKind::Heading,
            expanded: true,
            indented: false,
            ..Default::default()
        },
        Entry::Row(link) => SidebarItem {
            label: link.label.into(),
            header: false,
            icon: icons.invoke_icon_for(link.icon.into()),
            kind: SidebarKind::Page,
            expanded: false,
            indented: false,
            ..Default::default()
        },
    }
}

/// Shows `route` in the window: the route and its title, the rail domain that owns it (and the phone tab), and that domain's
/// sidebar rows with the row for the route highlighted. A shell screen keeps the domain shown and highlights no row. It does
/// not fetch the page's data; [`Shell::navigate`] does both.
fn show_route(ui: &AppWindow, route: &str) {
    ui.set_route(route.into());
    ui.set_page_title(
        page_title_of(route)
            .unwrap_or_else(|| "Not ported yet".to_owned())
            .into(),
    );
    let index = domain_for_route(route).unwrap_or(ui.get_shell_area().max(0) as usize);
    let Some(domain) = Domain::ALL.get(index).copied() else {
        return;
    };
    ui.set_shell_area(index as i32);
    ui.set_tab_selected(if index < PHONE_TABS { index as i32 } else { -1 });
    let icons = ui.global::<Icons>();
    ui.set_sidebar_title(domain.title().into());
    ui.set_sidebar_icon(icons.invoke_icon_for(domain.icon().into()));
    let rows: Vec<SidebarItem> = domain
        .entries()
        .iter()
        .map(|entry| sidebar_item(&icons, entry))
        .collect();
    ui.set_sidebar_rows(ModelRc::new(VecModel::from(rows)));
    let selected = domain.sidebar_index(route).map_or(-1, |row| row as i32);
    ui.set_sidebar_selected(selected);
}

/// The quick action menu (IA section 4): Personal's actions, grouped by domain. Each id is answered by `fab-picked` in `run`.
fn quick_categories() -> Vec<QuickCategory> {
    let group = |title: &str, items: &[(&str, &str, &str)]| QuickCategory {
        title: title.into(),
        items: ModelRc::new(VecModel::from(
            items
                .iter()
                .map(|(id, label, icon)| QuickItem {
                    id: (*id).into(),
                    label: (*label).into(),
                    icon: (*icon).into(),
                    enabled: true,
                    hint: "".into(),
                })
                .collect::<Vec<_>>(),
        )),
    };
    vec![
        group(
            "Personal",
            &[
                ("email", "New Email", "mail"),
                ("event", "New Event", "calendar-days"),
                ("note", "New Note", "notebook-pen"),
                ("notebook", "New Topic", "notebook"),
                ("todo", "New Task", "list-checks"),
                ("canvas", "New Canvas", "presentation"),
                ("asset", "New Asset", "folder-open"),
            ],
        ),
        group(
            "Finances",
            &[
                ("transaction", "New Transaction", "receipt"),
                ("bill", "New Bill", "credit-card"),
                ("wishlist", "New Wishlist Item", "gift"),
            ],
        ),
        group("Music", &[("metronome", "Metronome", "music")]),
        group("Media", &[("watchlist", "New Media", "film")]),
        group("Miscellaneous", &[("focus", "Focus Timer", "timer")]),
    ]
}

/// The status bar clock: local time as HH:MM (24 hours).
fn clock_text() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// The order of the theme button (SF.4, IA section 5): system, then light, then dark, then system again.
fn next_mode(mode: Mode) -> Mode {
    match mode {
        Mode::System => Mode::Light,
        Mode::Light => Mode::Dark,
        Mode::Dark => Mode::System,
    }
}

/// The theme button's label for a mode.
fn theme_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "Theme: light",
        Mode::Dark => "Theme: dark",
        Mode::System => "Theme: system",
    }
}

/// The status bar icon for a mode: a monitor for system, a sun for light, a moon for dark.
fn theme_icon(mode: Mode) -> &'static str {
    match mode {
        Mode::System => "monitor",
        Mode::Light => "sun",
        Mode::Dark => "moon",
    }
}

/// A nav link in the command palette: the web's GlobalCommandPalette entries. Each one is a link to a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub category: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub route: &'static str,
}

/// The palette's commands, in the web's order (its 20 entries, then Calendar and Canvas).
pub const COMMANDS: &[Command] = &[
    Command {
        category: "Navigation",
        title: "Dashboard",
        subtitle: "Hub stats and modules",
        route: "/",
    },
    Command {
        category: "Navigation",
        title: "Notebook",
        subtitle: "Personal notes and topic threads for quick info dumping",
        route: "/notebook",
    },
    Command {
        category: "Navigation",
        title: "Tasks",
        subtitle: "Task checklists and recurring tasks",
        route: "/tasks",
    },
    Command {
        category: "Navigation",
        title: "Projects & Kanban",
        subtitle: "Kanban boards and tasks",
        route: "/projects",
    },
    Command {
        category: "Navigation",
        title: "Habit Tracker",
        subtitle: "Streaks and 52-week grid",
        route: "/habits",
    },
    Command {
        category: "Navigation",
        title: "Assets",
        subtitle: "Files and folders in your drive",
        route: "/assets",
    },
    Command {
        category: "Navigation",
        title: "Mail",
        subtitle: "Personal inbox messages",
        route: "/mail",
    },
    Command {
        category: "Navigation",
        title: "Calendar",
        subtitle: "Days, events and the week ahead",
        route: "/calendar",
    },
    Command {
        category: "Navigation",
        title: "Canvas",
        subtitle: "Infinite canvases for notes, sketches and boards",
        route: "/canvas",
    },
    Command {
        category: "Finances",
        title: "Finances Overview",
        subtitle: "Net cashflow and accounts",
        route: "/finances",
    },
    Command {
        category: "Finances",
        title: "Bills",
        subtitle: "Recurring bills and services",
        route: "/finances/bills",
    },
    Command {
        category: "Finances",
        title: "Incomes & Deposits",
        subtitle: "Income streams and earnings",
        route: "/finances/incomes",
    },
    Command {
        category: "Finances",
        title: "Financial Wishlist",
        subtitle: "Planned gear and hardware purchases",
        route: "/finances/wishlist",
    },
    Command {
        category: "Finances",
        title: "Bank Accounts",
        subtitle: "Checking, savings, and balances",
        route: "/finances/accounts",
    },
    Command {
        category: "Health",
        title: "Fasting Tracker",
        subtitle: "Live timer & metabolic progress",
        route: "/health/fasting",
    },
    Command {
        category: "Health",
        title: "Workouts & Stretches",
        subtitle: "Gym exercises and timers",
        route: "/health/workouts",
    },
    Command {
        category: "Health",
        title: "Body Measurements",
        subtitle: "Weight targets and body dimensions",
        route: "/health/measurements",
    },
    Command {
        category: "Media",
        title: "Piano Studio",
        subtitle: "Repertoire, routines, and metronome",
        route: "/music/piano",
    },
    Command {
        category: "Media",
        title: "Guitar Studio",
        subtitle: "Fretboard, exercises, and tabs",
        route: "/music/guitar",
    },
    Command {
        category: "Media",
        title: "DJ Mixes",
        subtitle: "Set transitions and mix archive",
        route: "/music/dj",
    },
    Command {
        category: "Media",
        title: "Watchlist Matrix",
        subtitle: "Movies, TV series, and books",
        route: "/watchlist",
    },
    Command {
        category: "Media",
        title: "Housing Groceries",
        subtitle: "Shopping lists and pantry stores",
        route: "/housing/groceries",
    },
];

/// What a palette row opens: a page (a command's route), or a file or folder the drive search found.
#[derive(Clone)]
enum Pick {
    Route(&'static str),
    Drive(SearchHit),
}

/// The palette's state on the UI thread: the drive hits of the last search, what each row picks, and the pending search
/// timer. The drive search answers on another thread, so its reply is handed to the UI thread and reads this.
#[derive(Default)]
struct PaletteState {
    hits: Vec<SearchHit>,
    picks: Vec<Pick>,
    search: Option<Timer>,
}

thread_local! {
    static PALETTE: RefCell<PaletteState> = RefCell::new(PaletteState::default());
}

/// How long the palette waits after the last keystroke before it searches the drives (as the Assets page's search does).
const PALETTE_SEARCH_DELAY: Duration = Duration::from_millis(300);

/// The most drive hits the palette lists.
const PALETTE_DRIVE_HITS: usize = 20;

/// Fills the palette's rows: the commands whose title, subtitle or category contains `query` (case-insensitive), then the
/// drive hits of the last search. Records each row's pick, so a picked row index maps to what it opens.
fn fill_palette(ui: &AppWindow, query: &str) {
    let needle = query.trim().to_lowercase();
    let matches: Vec<&Command> = COMMANDS
        .iter()
        .filter(|command| {
            needle.is_empty()
                || [command.title, command.subtitle, command.category]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&needle))
        })
        .collect();
    // Each row shows its route's sidebar icon, as the nav rows do.
    let icons = ui.global::<Icons>();
    let (rows, picks) = PALETTE.with(|cell| {
        let state = cell.borrow();
        let mut rows: Vec<PaletteRow> = matches
            .iter()
            .map(|command| PaletteRow {
                title: command.title.into(),
                route: command.route.into(),
                subtitle: command.subtitle.into(),
                category: command.category.into(),
                icon: icons.invoke_icon_for(icon_of(command.route).into()),
            })
            .collect();
        let mut picks: Vec<Pick> = matches
            .iter()
            .map(|command| Pick::Route(command.route))
            .collect();
        for hit in &state.hits {
            rows.push(PaletteRow {
                title: hit.name.as_str().into(),
                route: "/assets".into(),
                subtitle: hit.location().into(),
                category: "Assets".into(),
                icon: icons.invoke_icon_for(hit.icon().into()),
            });
            picks.push(Pick::Drive(hit.clone()));
        }
        (rows, picks)
    });
    let highlight = if rows.is_empty() { -1 } else { 0 };
    PALETTE.with(|cell| cell.borrow_mut().picks = picks);
    ui.set_palette_rows(ModelRc::new(VecModel::from(rows)));
    ui.set_palette_highlight(highlight);
}

/// Starts the drive search for `query` once typing pauses: each keystroke replaces the timer, which cancels the one before.
fn schedule_drive_search(ui: &AppWindow, assets: &Rc<storage::Assets>, query: &str) {
    let query = query.trim().to_owned();
    let weak = ui.as_weak();
    let assets = assets.clone();
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, PALETTE_SEARCH_DELAY, move || {
        let asked = query.clone();
        let weak = weak.clone();
        assets.search_drives(&query, PALETTE_DRIVE_HITS, move |hits| {
            // The drive search may answer on another thread: its hits reach the palette on the UI thread.
            let _ = slint::invoke_from_event_loop(move || drive_hits_arrived(weak, asked, hits));
        });
    });
    PALETTE.with(|cell| cell.borrow_mut().search = Some(timer));
}

/// The drive search answered (UI thread). Its hits join the rows only while the palette still shows the query they were found for.
fn drive_hits_arrived(weak: slint::Weak<AppWindow>, asked: String, hits: Vec<SearchHit>) {
    let Some(ui) = weak.upgrade() else { return };
    if !ui.get_palette_open() || ui.get_palette_query().trim() != asked {
        return;
    }
    PALETTE.with(|cell| cell.borrow_mut().hits = hits);
    fill_palette(&ui, &asked);
}

/// Brings the toast model in line with the queue's visible toasts, newest first.
fn sync_toasts(queue: &ToastQueue, model: &VecModel<ToastItem>) {
    let rows: Vec<ToastItem> = queue.visible().into_iter().map(toast_entry).collect();
    sync_model(model, &rows, |row| row.id);
}

fn toast_entry(record: &Record) -> ToastItem {
    ToastItem {
        id: record.id,
        tone: toast_tone(record.tone),
        title: record.title.as_str().into(),
        description: record.description.as_str().into(),
        icon_name: record.icon.as_deref().unwrap_or_default().into(),
        action_label: record.action_label.as_deref().unwrap_or_default().into(),
        aria_label: record.close_label.as_str().into(),
        closing: record.closing,
    }
}

fn toast_tone(tone: Tone) -> ToastTone {
    match tone {
        Tone::Neutral => ToastTone::Neutral,
        Tone::Success => ToastTone::Success,
        Tone::Warning => ToastTone::Warning,
        Tone::Danger => ToastTone::Danger,
        Tone::Info => ToastTone::Info,
    }
}

/// The menu glue: answers the `MenuNav` callbacks that the ContextMenus read their rows through (as Rimelight Space does).
pub(crate) mod menu_glue {
    use crate::generated::{CheckState, MenuItem, MenuItemKind, MenuNav, MenuRow, UiPalette};

    rimelight_ui_kit::wire_menu!(
        MenuItem,
        MenuRow,
        MenuNav,
        MenuItemKind,
        CheckState,
        UiPalette
    );
}

/// The select glue: answers the `SelectNav` callbacks that every Select and InputMenu reads its label, keys and filter through.
pub(crate) mod select_glue {
    use crate::generated::{SelectItem, SelectNav};

    rimelight_ui_kit::wire_select!(SelectItem, SelectNav);
}

/// Applies the interface language: `pt` is the Portuguese translation (translations/pt-BR), anything else English. The status bar's
/// Language menu shows the choice (`language-index`: 0 English, 1 Português). The status bar and the Settings page both call it.
pub fn apply_language(ui: &AppWindow, code: &str) {
    let portuguese = code == "pt";
    // The bundled translation is picked by its locale; "" is the source language (English).
    let _ = slint::select_bundled_translation(if portuguese { "pt-BR" } else { "" });
    crate::theme::style::install_ui_strings(ui, portuguese);
    ui.set_language_index(if portuguese { 1 } else { 0 });
}

/// The tray menu is a Windows menu, so it takes the app's choice (1 like Windows, 2 dark, 3 light), as Media's does.
pub(crate) fn sync_menu_theme(mode: Mode) {
    rimelight_platform::set_menu_theme(match mode {
        Mode::System => 1,
        Mode::Dark => 2,
        Mode::Light => 3,
    });
}

/// Sets the theme mode: the window's colours, the status bar button's label and icon, and the mode the button cycles from.
fn set_theme(ui: &AppWindow, current: &Mutex<Mode>, mode: Mode) {
    if let Ok(mut held) = current.lock() {
        *held = mode;
    }
    theme::set_mode(ui, mode);
    sync_menu_theme(mode);
    ui.set_theme_label(theme_label(mode).into());
    ui.set_theme_icon(theme_icon(mode).into());
}

/// True while a session is signed in (the sign-in screen is gone).
fn signed_in(ui: &AppWindow) -> bool {
    ui.global::<Session>().get_signed_in()
}

/// Loads what the signed-in person's shell shows: the name, email and initials, and the saved language, theme and text scale.
/// Called when the session is signed in (the sign-in itself, and at start when a session was saved).
fn load_account(weak: &slint::Weak<AppWindow>, api: &ApiClient, mode: &Arc<Mutex<Mode>>) {
    let me_weak = weak.clone();
    api.me(move |result| {
        let Ok(me) = result else { return };
        let _ = me_weak.upgrade_in_event_loop(move |ui| {
            let name = me
                .display_name
                .clone()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| me.email.clone());
            ui.set_user_name(name.as_str().into());
            ui.set_user_initials(profile::initials(&name).as_str().into());
            ui.set_user_email(me.email.as_str().into());
        });
    });

    let settings_weak = weak.clone();
    let mode = mode.clone();
    api.user_settings(move |result| {
        let Ok(saved) = result else { return };
        let _ = settings_weak.upgrade_in_event_loop(move |ui| {
            apply_language(&ui, &saved.language);
            set_theme(&ui, &mode, settings::mode_of(&saved.theme));
            theme::set_text_scale(&ui, settings::scale_of(saved.zoom));
        });
    });
}

/// Reads the bell's list: the newest notifications and the unread count (the badge). A failed read keeps the list as it is.
fn load_notices(weak: &slint::Weak<AppWindow>, api: &ApiClient) {
    let weak = weak.clone();
    api.notifications(move |result| {
        let Ok(list) = result else { return };
        let _ = weak.upgrade_in_event_loop(move |ui| {
            let now = Utc::now();
            let rows: Vec<NotificationRow> = list
                .notifications
                .iter()
                .map(|item| notification_row(item, now))
                .collect();
            ui.set_notifications(ModelRc::new(VecModel::from(rows)));
            ui.set_notification_count(list.unread_count as i32);
        });
    });
}

/// One notification as the panel's row.
fn notification_row(item: &Notification, now: DateTime<Utc>) -> NotificationRow {
    NotificationRow {
        id: item.id.as_str().into(),
        title: item.title.as_str().into(),
        body: item.body.as_str().into(),
        time: relative_time(&item.created_at, now).into(),
        route: item.route.as_deref().unwrap_or("").into(),
        unread: item.is_unread(),
    }
}

/// The age of a notification as a short label: "now", "5m", "3h" or "2d". Empty when the time cannot be read.
fn relative_time(created: &str, now: DateTime<Utc>) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(created) else {
        return String::new();
    };
    let minutes = (now - at.with_timezone(&Utc)).num_minutes();
    match minutes {
        m if m < 1 => "now".to_owned(),
        m if m < 60 => format!("{m}m"),
        m if m < 24 * 60 => format!("{}h", m / 60),
        m => format!("{}d", m / (24 * 60)),
    }
}

/// Saves the language on the server. The choice applies at once; a failed save is only logged.
fn save_language(api: &ApiClient, code: &str) {
    let patch = UserSettingsPatch {
        language: Some(code),
        ..Default::default()
    };
    api.update_settings(&patch, |result| {
        if let Err(error) = result {
            eprintln!("rimelight: could not save the language: {error}");
        }
    });
}

/// What the About overlay shows: the app's version and, for installed copies, the update check. `check` runs on a worker
/// thread and returns the sentence the overlay shows.
pub struct About {
    pub version: String,
    pub check: Option<Arc<dyn Fn() -> String + Send + Sync>>,
}

/// The backend update the desktop app offers after sign-in: this app's version, the build of the Worker bundled with it, and the
/// job that updates the backend. `run` blocks, so the shell calls it on a worker thread. Its first argument reports the step; its
/// second asks the owner to confirm the permanent deletions (the list) and returns true only on an explicit yes.
pub struct BackendUpdate {
    pub version: String,
    pub build: String,
    pub run: Arc<BackendJob>,
}

/// The job that updates the backend: see [`BackendUpdate`].
pub type BackendJob = dyn Fn(&dyn Fn(BackendStep), &dyn Fn(&[String]) -> bool) -> Result<BackendOutcome, String>
    + Send
    + Sync;

/// The steps a backend update reports: signing in, checking the backend, updating it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendStep {
    SignIn,
    Checking,
    Updating,
}

/// How a backend update ended: updated, or stopped at the confirmation (nothing was changed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendOutcome {
    Updated,
    Cancelled,
}

/// The backend this app's version needs, as a release. A deployed backend older than this makes the update required: the overlay
/// has no Later and cannot be dismissed. Raise it to the release that first needs a newer backend.
const MIN_BACKEND: &str = "0.0.0";

/// How an update is offered: optional (Later hides it until the app restarts) or required (it cannot be dismissed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    Optional,
    Required,
}

/// Whether to offer the backend update, from what the backend reports and what this app ships with. The offer needs a different
/// build, and a deployed version that is not newer than this app (so an older copy never offers a downgrade). A deployed version
/// that is not reported counts as "0.0.0".
fn backend_offer(
    deployed: Option<&str>,
    deployed_build: Option<&str>,
    bundled_build: &str,
    app: &str,
) -> Option<Offer> {
    if deployed_build == Some(bundled_build) {
        return None;
    }
    let deployed = deployed.unwrap_or("0.0.0");
    if version_is_newer(deployed, app) {
        return None;
    }
    Some(if version_is_newer(MIN_BACKEND, deployed) {
        Offer::Required
    } else {
        Offer::Optional
    })
}

/// The overlay's stages (about.slint's BackendUpdateOverlay `stage`).
const STAGE_PROMPT: i32 = 0;
const STAGE_BUSY: i32 = 1;
const STAGE_CONFIRM: i32 = 2;
const STAGE_FAILED: i32 = 3;
const STAGE_DONE: i32 = 4;
const STAGE_CANCELLED: i32 = 5;

/// The backend update's shared state: the window, the update, the flags, and the answer the confirmation waits for. The check
/// (UI thread), the overlay's callbacks and the worker thread all reach it.
struct BackendFlow {
    ui: slint::Weak<AppWindow>,
    update: BackendUpdate,
    /// Set by Later: an optional offer stays hidden until the app restarts (a reload does not bring it back).
    later: AtomicBool,
    /// True while the job runs. Only one run at a time.
    running: AtomicBool,
    /// The sender the confirmation's worker thread waits on. Delete and update send true, Cancel sends false.
    answer: Mutex<Option<mpsc::Sender<bool>>>,
}

impl BackendFlow {
    fn new(ui: slint::Weak<AppWindow>, update: BackendUpdate) -> Self {
        Self {
            ui,
            update,
            later: AtomicBool::new(false),
            running: AtomicBool::new(false),
            answer: Mutex::new(None),
        }
    }
}

/// What the desktop app asks of the window before [`run`]: the tray (the setting) and a start hidden (`--background`). The
/// web app sets nothing: no tray, no single instance, the window shows.
#[derive(Clone, Copy, Debug)]
pub struct DesktopWindow {
    pub tray: bool,
    pub start_hidden: bool,
}

thread_local! {
    static DESKTOP: Cell<Option<DesktopWindow>> = const { Cell::new(None) };
    /// The tray icon was created (Windows). Slint does not report a failed icon.
    static TRAY_LIVE: Cell<bool> = const { Cell::new(false) };
    /// A real quit (the tray's Quit): the close quits instead of hiding.
    static QUITTING: Cell<bool> = const { Cell::new(false) };
    /// The first-close message shows once per run.
    static TRAY_NOTICE: Cell<bool> = const { Cell::new(false) };
    /// The tray icon, kept for the life of the app.
    static TRAY: RefCell<Option<crate::generated::PersonalTray>> = const { RefCell::new(None) };
}

/// Sets the desktop window's behaviour. The desktop app calls it before [`run`].
pub fn set_desktop_window(window: DesktopWindow) {
    DESKTOP.with(|d| d.set(Some(window)));
}

fn tray_requested() -> bool {
    DESKTOP.with(Cell::get).is_some_and(|d| d.tray)
}

fn close_inputs() -> CloseInputs {
    CloseInputs {
        tray_setting: tray_requested(),
        tray_available: TRAY_LIVE.with(Cell::get),
        quitting: QUITTING.with(Cell::get),
        main_window: true,
    }
}

/// The first close into the tray says the app is still running (once per run).
fn tray_notice() {
    if TRAY_NOTICE.with(|n| n.replace(true)) {
        return;
    }
    rimelight_ui_kit::toast::announce(
        rimelight_ui_kit::toast::Tone::Info,
        "Rimelight Personal is still running in the system tray. Choose Quit there to close it.",
    );
}

fn show_main(ui: &AppWindow) {
    let _ = ui.show();
    #[cfg(windows)]
    rimelight_platform::focus_window(ui.window());
}

/// Creates the tray icon when the desktop app asks for it: Open, New Email and Quit. Windows only in effect.
/// The tray's Actions submenu: every quick action menu item, in the menu's order.
fn tray_actions() -> ModelRc<TrayAction> {
    let rows: Vec<TrayAction> = quick_categories()
        .iter()
        .flat_map(|category| category.items.iter())
        .map(|item| TrayAction {
            id: item.id,
            title: item.label,
            enabled: true,
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

fn start_tray(ui: &AppWindow, tabs: RcWeak<Tabs>) {
    if !cfg!(windows) || !tray_requested() {
        return;
    }
    let Ok(tray) = crate::generated::PersonalTray::new() else {
        return;
    };
    let open_weak = ui.as_weak();
    tray.on_open_requested(move || {
        if let Some(ui) = open_weak.upgrade() {
            show_main(&ui);
        }
    });
    // The Actions submenu is the quick action menu's items, and a pick runs the same action as the menu does.
    tray.set_tray_actions(tray_actions());
    let action_ui = ui.as_weak();
    tray.on_action_requested(move |id| {
        if let Some(ui) = action_ui.upgrade() {
            show_main(&ui);
            ui.invoke_fab_picked(id);
        }
    });
    tray.on_quit_requested(move || {
        if let Some(tabs) = tabs.upgrade() {
            tabs.flush();
        }
        QUITTING.with(|q| q.set(true));
        let _ = slint::quit_event_loop();
    });
    if tray.show().is_ok() {
        TRAY_LIVE.with(|t| t.set(true));
        TRAY.with(|t| *t.borrow_mut() = Some(tray));
    }
}

/// Opens the shell window at `start` (a route, checked with `canonical`) with the theme `mode`, and runs the event loop until
/// the window closes. Used by the desktop app and the web app. The API and the Access application are `instance`; requests
/// carry the signed-in session's bearer token. The workspaces are saved in the app's own data folder and restored at start.
/// `backend` is the backend update the desktop app offers after sign-in (None: the web app, or no bundled backend).
pub fn run(
    start: &str,
    mode: Mode,
    instance: InstanceConfig,
    about: About,
    backend: Option<BackendUpdate>,
) -> Result<(), slint::PlatformError> {
    // The canvas route names are Personal's (`/canvas`, `/canvas/{id}`). Set before any route is read (the tab titles too).
    // The keymap (Personal's own catalogue and overrides) is set before any window or key handler can read it.
    crate::keymap::load();
    canvas_ui::set_route_scheme(canvas_ui::RouteScheme::Personal);
    let ui = AppWindow::new()?;
    crate::keymap::wire_settings(&ui);
    // One running copy (desktop only): a later start shows this window and exits.
    #[cfg(windows)]
    let _instance = match DESKTOP.with(Cell::get) {
        Some(desktop) => {
            let weak = ui.as_weak();
            match rimelight_platform::acquire_single_instance(
                "RimelightPersonal",
                !desktop.start_hidden,
                move || {
                    let weak = weak.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            show_main(&ui);
                        }
                    });
                },
            ) {
                Ok(Some(guard)) => Some(guard),
                Ok(None) => return Ok(()),
                Err(reason) => {
                    rimelight_platform::log_line(&format!("single instance: {reason}"));
                    None
                }
            }
        }
        None => None,
    };
    ui.set_rail_items(ModelRc::new(VecModel::from(rail_items(&ui))));
    ui.set_tab_items(ModelRc::new(VecModel::from(phone_tab_items(&ui))));
    ui.set_more_areas(ModelRc::new(VecModel::from(more_items(&ui))));
    ui.set_mac_keys(cfg!(target_os = "macos"));
    refresh_shortcuts(&ui);
    menu_glue::wire_nav(&ui.global::<MenuNav>());
    select_glue::wire_nav(&ui.global::<crate::generated::SelectNav>());
    wire_about(&ui, about);

    // Sign-in first: the pages' API client carries the bearer token of the session.
    let auth = session::wire(&ui, instance.clone());
    let client = ApiClient::new(instance.api_base.clone()).with_bearer(auth.session.clone());
    let api = Arc::new(client);
    // Todos and Projects make their own requests; they carry the same session header.
    let todo_api = todos::http_api_signed(instance.api_base.clone(), auth.session.clone());
    // Notes and Notebooks share one transport (packages/notebook_ui); the two pages each take their API over it.
    let notes_transport = notes::http_transport(instance.api_base.clone(), auth.session.clone());
    let notes_api = notebook_ui::notes::api(notes_transport.clone());
    let notebooks_api = notebook_ui::notebooks::api(notes_transport);
    let projects_api = rimelight_personal_feature_projects::http_api_signed(
        instance.api_base.clone(),
        auth.session.clone(),
    );

    // The theme mode is shared with the account's load (a worker thread answers it), so it sits behind a lock.
    let start_mode = mode;
    let mode = Arc::new(Mutex::new(start_mode));
    set_theme(&ui, &mode, start_mode);
    {
        let weak = ui.as_weak();
        let mode = mode.clone();
        ui.on_theme_clicked(move || {
            let Some(ui) = weak.upgrade() else { return };
            let current = mode.lock().map(|held| *held).unwrap_or(Mode::System);
            set_theme(&ui, &mode, next_mode(current));
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_zoom_changed(move |value| {
            if let Some(ui) = weak.upgrade() {
                ui.set_zoom_applied(value);
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_fullscreen_clicked(move || {
            if let Some(ui) = weak.upgrade() {
                let window = ui.window();
                window.set_fullscreen(!window.is_fullscreen());
            }
        });
    }
    // The status bar Pin button keeps the window above the others. A winit call, so only on the desktop targets: elsewhere the
    // button is not drawn (`pin-supported` stays false).
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    {
        ui.set_pin_supported(true);
        let weak = ui.as_weak();
        ui.on_pin_toggled(move |on| {
            if let Some(ui) = weak.upgrade() {
                let level = if on {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                };
                let _ = ui.window().with_winit_window(|w| w.set_window_level(level));
            }
        });
    }
    // The Language menu: 0 English, 1 Português. The choice applies here and is saved on the account (as the Settings page's is).
    {
        let weak = ui.as_weak();
        let api = api.clone();
        ui.on_language_picked(move |index| {
            let Some(ui) = weak.upgrade() else { return };
            let code = if index == 1 { "pt" } else { "en" };
            apply_language(&ui, code);
            save_language(&api, code);
        });
    }
    // The status bar clock: set now, then once a second.
    ui.set_clock_text(clock_text().into());
    let clock = Timer::default();
    {
        let weak = ui.as_weak();
        clock.start(TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_clock_text(clock_text().into());
            }
        });
    }
    let categories = quick_categories();
    ui.set_quick_item_count(
        categories
            .iter()
            .map(|category| category.items.row_count())
            .sum::<usize>() as i32,
    );
    ui.set_quick_categories(ModelRc::new(VecModel::from(categories)));

    let focus = focus::Focus::new(&ui);
    // The Focus controller is cloned for the health hook: a routine's stretch steps start the Focus card's timer.
    let focus_controller = focus.controller().clone();
    let routine_ui = ui.as_weak();
    // The Assets page's uploads in flight are kept beside the workspaces file, so they resume after a restart.
    let uploads_dir = rimelight_shell::workspace::app_data_folder(APP_FOLDER)
        .unwrap_or_else(|| std::env::temp_dir().join(APP_FOLDER))
        .join("uploads");
    let assets = Rc::new(storage::Assets::new(
        &ui,
        (*api).clone(),
        &instance.api_base,
        instance.app_origin(),
        uploads_dir,
    ));
    // The Admin routes call the origin-rooted admin API (/api/admin/...), through the same signed client.
    let admin = admin::Admin::new(
        &ui,
        Arc::new(
            rimelight_personal_feature_storage::PersonalOriginTransport::new(
                (*api).clone(),
                instance.app_origin(),
            ),
        ),
    );
    // Music recordings upload into the owner's drive, through the same signed transport the Assets page uses.
    let music_api = rimelight_personal_feature_music::http_api(
        (*api).clone(),
        Arc::new(
            rimelight_personal_feature_storage::PersonalDriveTransport::new(
                (*api).clone(),
                &instance.api_base,
            ),
        ),
    );
    #[cfg(not(target_arch = "wasm32"))]
    let drops = FileDrops::install(ui.window());
    #[cfg(not(target_arch = "wasm32"))]
    let drops_ui = ui.as_weak();
    #[cfg(not(target_arch = "wasm32"))]
    let drop_assets = assets.clone();
    #[cfg(not(target_arch = "wasm32"))]
    let subscription = drops.subscribe(move |drop| {
        // The route decides the target: the Assets page uploads the files into its open folder, a canvas route adds them
        // to the canvas, and any other route ignores the drop.
        let route = drops_ui
            .upgrade()
            .map(|ui| ui.get_route().to_string())
            .unwrap_or_default();
        let on_assets = route == "/assets";
        let on_canvas = canvas_page::canvas_id_of(&route).is_some();
        match drop {
            crate::platform::FileDrop::Hovered(_) => {
                if on_assets {
                    drop_assets.drop_hover(true);
                } else if on_canvas {
                    canvas_page::drop_hover(true);
                }
            }
            crate::platform::FileDrop::HoveredCancelled => {
                drop_assets.drop_hover(false);
                canvas_page::drop_hover(false);
            }
            crate::platform::FileDrop::Dropped(path) => {
                if on_assets {
                    drop_assets.files_dropped(path.clone());
                } else if on_canvas {
                    canvas_page::drop_hover(false);
                    canvas_page::files_dropped(vec![path.clone()], None);
                }
            }
        }
    });
    // The subscription lives as long as the shell; dropping it would stop the file drops.
    #[cfg(not(target_arch = "wasm32"))]
    std::mem::forget(subscription);

    // The toasts: one queue and one model. Pages announce through rimelight_ui_kit::toast::announce; the timer below moves
    // them into the queue and counts them down.
    let queue = Rc::new(RefCell::new(ToastQueue::new()));
    let toasts = Rc::new(VecModel::<ToastItem>::default());
    ui.set_toasts(ModelRc::new(toasts.clone()));
    let toast_timer = Timer::default();
    {
        let queue = queue.clone();
        let toasts = toasts.clone();
        toast_timer.start(
            TimerMode::Repeated,
            Duration::from_millis(TICK_MS),
            move || {
                let mut queue = queue.borrow_mut();
                for toast in take_announced() {
                    queue.show(toast);
                }
                queue.tick(TICK_MS as u32);
                sync_toasts(&queue, &toasts);
            },
        );
    }

    // The global quick to-do modal. Its state reaches the window's properties through `notify`. A save bumps `saved_seq`;
    // the notify sees the change, and the Todos page reloads when it is the open route.
    let quick_todo = {
        let weak = ui.as_weak();
        let seen_saved = Arc::new(AtomicU64::new(0));
        QuickTodoController::new(todo_api.clone(), move |view: QuickTodoView| {
            let saved = seen_saved.swap(view.saved_seq, Ordering::SeqCst) != view.saved_seq;
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_quick_todo_open(view.open);
                ui.set_quick_todo_busy(view.busy);
                ui.set_quick_todo_error(view.error.clone().unwrap_or_default().into());
                if saved && ui.get_route() == "/tasks" {
                    ui.global::<TodosState>().invoke_refresh_requested();
                }
            });
        })
    };

    // The workspaces: the saved ones come back as they were, else one blank workspace. Saved in Personal's app data folder.
    let store: Rc<dyn Store> = match FileStore::in_app_data(APP_FOLDER) {
        Some(store) => Rc::new(store),
        None => {
            eprintln!("rimelight: no app data folder, so the workspaces are not saved");
            Rc::new(MemoryStore::default())
        }
    };
    let (workspaces, saver, loaded) = startup::<PersonalRoutes>(store);
    let tabs = Tabs::new(&ui, workspaces, saver);
    let copier = LinkCopier {
        queue: queue.clone(),
        toasts: toasts.clone(),
    };
    // The canvas (packages/canvas_ui) runs on Space's client at Personal's API base (no version prefix), with the Access
    // header of the session on each request. Its page data comes from the DataSource set here.
    let canvas_bearer = auth.session.clone();
    let canvas_client = CanvasApiClient::new(instance.api_base.clone(), "").with_headers(
        move || match canvas_bearer.credential() {
            Some(header) => vec![(header.name, header.value)],
            None => vec![],
        },
    );
    let data: DataCell = Rc::default();
    *data.borrow_mut() = Some(Arc::new(DataSource::new(
        Arc::new(canvas_client),
        Arc::new(PersonalSession {
            bearer: auth.session.clone(),
        }),
    )));
    let canvas = canvas_page::wire(&ui, data.clone());
    let canvas_lists = canvas_list::wire(&ui, data.clone());
    let shell = Rc::new(Shell {
        ui: ui.clone_strong(),
        tabs: tabs.clone(),
        copier,
        todos: todos::tasks_glue::TodosPage::new(&ui, todo_api.clone()),
        habits: habits::Habits::new(&ui, api.clone(), rimelight_personal_feature_habits::today()),
        watchlist: watchlist::Watchlist::new(&ui, api.clone()),
        notes: notes::notes_glue::NotesPage::new(&ui, notes_api),
        overview: overview::Overview::new(&ui, api.clone()),
        projects: projects::Projects::new(&ui, projects_api.clone()),
        finances: finances::Finances::new(&ui, api.clone()),
        housing: housing::Housing::new(&ui, api.clone()),
        health: health::Health::new(
            &ui,
            api.clone(),
            Arc::new(rimelight_personal_feature_health::SystemFeedback),
            move |steps: Vec<Stretch>| {
                focus_controller.start_stretches(steps);
                if let Some(ui) = routine_ui.upgrade() {
                    ui.global::<FocusState>().set_open(true);
                }
            },
        ),
        // The mail page's live socket starts here, with the app, and reads the session the API client uses.
        inbox: inbox::Inbox::new(
            &ui,
            api.clone(),
            auth.session.clone(),
            instance.api_base.clone(),
        ),
        #[cfg(not(target_arch = "wasm32"))]
        music: music::Music::new(
            &ui,
            music_api.clone(),
            Rc::new(crate::platform::System),
            drops.clone(),
        ),
        #[cfg(target_arch = "wasm32")]
        music: music::Music::new(&ui, music_api.clone()),
        notebooks: notebooks::notebooks_glue::NotebooksPage::new(&ui, notebooks_api),
        profile: profile::Profile::new(&ui, api.clone()),
        settings: settings::Settings::new(&ui, api.clone()),
        assets,
        admin,
        _canvas: canvas,
        _canvas_lists: canvas_lists,
        _focus: focus,
        _toasts: toast_timer,
        _clock: clock,
        #[cfg(not(target_arch = "wasm32"))]
        _drops: drops,
    });
    // The utility language (`Ui`, `Router`), once per window. A Router link opens in the focused tab, as a sidebar pick does.
    let weak_router = Rc::downgrade(&shell);
    crate::theme::style::install_ui(&ui, move |href| {
        if let Some(shell) = weak_router.upgrade() {
            shell.navigate(href);
        }
    });
    // After the Notebooks page is built (it installs its shared add-field keys), the entry field reads its keys from the keymap.
    crate::keymap::wire_notebook_composer(&ui);
    // The backend update (desktop, saved settings): its overlay and callbacks. None leaves the overlay unused.
    let backend = backend.map(|update| Arc::new(BackendFlow::new(ui.as_weak(), update)));
    if let Some(flow) = &backend {
        wire_backend(&ui, flow, api.clone(), mode.clone());
    }
    // A notification click opens its thread through the shell. The shell is held weakly, so the mail page keeps no cycle.
    {
        let weak_shell = Rc::downgrade(&shell);
        inbox::set_navigator(move |route| {
            if let Some(shell) = weak_shell.upgrade() {
                shell.navigate(route);
            }
        });
    }
    // After sign-in, the person, their saved settings and the notifications load, and the page the user is on loads its data again
    // (the first load happened before the sign-in). A session restored at start runs this too.
    {
        let shell = shell.clone();
        let (weak, api, mode) = (ui.as_weak(), api.clone(), mode.clone());
        let backend = backend.clone();
        ui.global::<Session>().on_reload_page(move || {
            load_account(&weak, &api, &mode);
            load_notices(&weak, &api);
            if let Some(flow) = &backend {
                check_backend(flow, &api);
            }
            let route = shell.ui.get_route().to_string();
            shell.navigate(&route);
        });
    }
    // The bell: the list is read each time the panel opens, and every minute while signed in. Its rows: a click marks the row read and
    // opens its route in the focused tab; the button dismisses it; "Mark all read" marks every row.
    {
        let (weak, api) = (ui.as_weak(), api.clone());
        ui.on_notifications_clicked(move || {
            if let Some(ui) = weak.upgrade()
                && signed_in(&ui)
            {
                load_notices(&weak, &api);
            }
        });
    }
    let weak_shell = Rc::downgrade(&shell);
    {
        let (weak, api) = (ui.as_weak(), api.clone());
        ui.on_notification_opened(move |id, route| {
            let Some(ui) = weak.upgrade() else { return };
            if let Some(shell) = weak_shell.upgrade()
                && !route.is_empty()
            {
                shell.navigate(&route);
            }
            let (after, api_after) = (ui.as_weak(), api.clone());
            api.mark_notification_read(id.as_str(), move |_| load_notices(&after, &api_after));
        });
    }
    {
        let (weak, api) = (ui.as_weak(), api.clone());
        ui.on_notification_dismissed(move |id| {
            let after = weak.clone();
            let api_after = api.clone();
            api.delete_notification(id.as_str(), move |_| load_notices(&after, &api_after));
        });
    }
    {
        let (weak, api) = (ui.as_weak(), api.clone());
        ui.on_notifications_read_all(move || {
            let after = weak.clone();
            let api_after = api.clone();
            api.mark_all_notifications_read(move |_| load_notices(&after, &api_after));
        });
    }
    // Polls the bell's list every minute, while signed in. The timer lives as long as this function (the window's event loop).
    let notices_timer = Timer::default();
    {
        let (weak, api) = (ui.as_weak(), api.clone());
        notices_timer.start(TimerMode::Repeated, Duration::from_secs(60), move || {
            if let Some(ui) = weak.upgrade()
                && signed_in(&ui)
            {
                load_notices(&weak, &api);
            }
        });
    }

    // Android system Back, after the overlays (Slint's close-topmost-overlay): the focused tab steps back in its history. False when
    // there is no history, so the system finishes the activity.
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_system_back(move || {
            let Some(shell) = weak_shell.upgrade() else {
                return false;
            };
            if shell.tabs.edit(|pages| pages.can_back()) != Some(true) {
                return false;
            }
            shell.back();
            true
        });
    }

    // Closing the window saves the workspaces at once, then the window hides as it did before.
    {
        let exit = Rc::downgrade(&tabs);
        ui.window().on_close_requested(move || {
            if let Some(tabs) = exit.upgrade() {
                tabs.flush();
            }
            match close_action(close_inputs()) {
                CloseAction::HideToTray => tray_notice(),
                CloseAction::Quit => {
                    let _ = slint::quit_event_loop();
                }
                CloseAction::CloseWindow => {}
            }
            CloseRequestResponse::HideWindow
        });
    }
    start_tray(&ui, Rc::downgrade(&tabs));

    // The rail: a domain opens its first page. The sidebar: a row of the active domain opens its route.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_rail_activated(move |index| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let route = usize::try_from(index)
            .ok()
            .and_then(|i| Domain::ALL.get(i))
            .and_then(|domain| domain.first_route());
        if let Some(route) = route {
            shell.navigate(route);
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    let weak_ui = ui.as_weak();
    ui.on_sidebar_activated(move |index| {
        let (Some(shell), Some(ui)) = (weak_shell.upgrade(), weak_ui.upgrade()) else {
            return;
        };
        let route = usize::try_from(ui.get_shell_area())
            .ok()
            .and_then(|i| Domain::ALL.get(i))
            .and_then(|domain| {
                usize::try_from(index)
                    .ok()
                    .and_then(|row| domain.route_at(row))
            });
        if let Some(route) = route {
            shell.navigate(route);
        }
    });
    // A sidebar row opened in a new tab (Ctrl+click, Cmd+click or a middle-button click).
    let weak_shell = Rc::downgrade(&shell);
    let weak_ui = ui.as_weak();
    ui.on_sidebar_opened_in_new_tab(move |index| {
        let (Some(shell), Some(ui)) = (weak_shell.upgrade(), weak_ui.upgrade()) else {
            return;
        };
        let route = usize::try_from(ui.get_shell_area())
            .ok()
            .and_then(|i| Domain::ALL.get(i))
            .and_then(|domain| {
                usize::try_from(index)
                    .ok()
                    .and_then(|row| domain.route_at(row))
            });
        if let Some(route) = route {
            shell.open_new_tab(route);
        }
    });
    // The phone tab bar: the first four domains open their first page; More opens the More list in the drawer.
    let weak_shell = Rc::downgrade(&shell);
    let weak_ui = ui.as_weak();
    ui.on_tab_activated(move |index| {
        let (Some(shell), Some(ui)) = (weak_shell.upgrade(), weak_ui.upgrade()) else {
            return;
        };
        match usize::try_from(index).ok().and_then(|i| Domain::ALL.get(i)) {
            Some(domain) if index >= 0 && (index as usize) < PHONE_TABS => {
                if let Some(route) = domain.first_route() {
                    shell.navigate(route);
                }
            }
            _ => {
                ui.set_more_view(true);
                ui.set_drawer_open(true);
            }
        }
    });
    // The More list: a domain picked from it opens its first page.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_more_area_activated(move |index| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let route = usize::try_from(index)
            .ok()
            .and_then(|i| Domain::ALL.get(PHONE_TABS + i))
            .and_then(|domain| domain.first_route());
        if let Some(route) = route {
            shell.navigate(route);
        }
    });

    // Back and forward (the tab row's buttons, Alt+Left and Right, Ctrl+[ and Ctrl+], and mouse buttons 4 and 5).
    let weak_shell = Rc::downgrade(&shell);
    ui.on_back_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.back();
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_forward_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.forward();
        }
    });

    // The tile groups: a click focuses a group, a tab's press activates or closes it, and the page area's size lays them out.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_tile_group_focused(move |group| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.focus_group(group);
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_tile_tab_activated(move |group, index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.select_tab(group, index);
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_tile_tab_closed(move |group, index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.close_tab(group, index);
        }
    });
    // A right press on a tab: its group is focused and the tab menu is filled for that tab (the markup opens it at the pointer).
    let weak_shell = Rc::downgrade(&shell);
    ui.on_tile_tab_context_requested(move |group, index, _x, _y| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let rows = shell.tab_menu_rows(group, index);
        shell.ui.set_open_tab_menu(tab_menu_items(&rows));
    });
    // A drag of a bar between groups resizes the split behind it.
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_tile_handle_dragged(move |index, x, y| {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            if let Ok(at) = usize::try_from(index)
                && shell.tabs.drag_handle(at, x, y)
            {
                shell.tabs.sync();
            }
        });
    }
    {
        let tabs = tabs.clone();
        ui.on_tile_area_resized(move |width, height| {
            tabs.set_area(width, height);
            tabs.sync();
        });
    }
    // A page tab dragged in a group's strip: the first move starts the drag, and the ghost and the drop preview follow the pointer.
    // Phone has one group and no drag. A drop runs its plan; Escape cancels.
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_tile_drag_moved(move |group, index, x, y| {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            if shell.ui.get_phone() {
                return;
            }
            if let (Ok(source), Ok(at)) = (u32::try_from(group), usize::try_from(index))
                && shell.tabs.tile_drag_moved(source, at, x, y)
            {
                shell.tabs.sync_drag(&shell.ui);
            }
        });
    }
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_tile_drag_dropped(move |_group, _index, x, y| {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            if shell.tabs.tile_drag_dropped(x, y) {
                shell.show_active();
            } else {
                shell.tabs.sync();
            }
        });
    }
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_tile_drag_escaped(move || {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            if shell.tabs.tile_drag_cancelled() {
                shell.tabs.sync();
            }
        });
    }
    // The tab menu's pick, on the tab it was opened on.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_open_tab_menu_picked(move |index, id| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Ok(at) = usize::try_from(index) {
            shell.tab_menu_pick(at, id.as_str());
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_share_menu_picked(move |id| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.share_pick(id.as_str());
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_page_menu_picked(move |id| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.page_menu_pick(id.as_str());
        }
    });
    // Ctrl+Alt+Shift+T (Cmd+Option+Shift+T on macOS) reopens the last closed tab.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_reopen_tab_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.reopen_tab();
        }
    });

    // The workspace strip: a click opens that workspace, its X closes it, "+" opens a new one on Home, and a right press (or the
    // sheet row's "more") fills the workspace menu. A tab dragged in the strip moves the workspace.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_workspace_activated(move |index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.switch_workspace(index);
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_workspace_closed(move |index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.close_workspace(index);
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_new_workspace_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.new_workspace();
        }
    });
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_workspace_drag_moved(move |index, x, _y| {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            if let Ok(at) = usize::try_from(index)
                && shell.tabs.workspace_drag_moved(at, x)
            {
                shell.tabs.sync();
            }
        });
    }
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_workspace_drag_dropped(move |_index, x, _y| {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            shell.tabs.workspace_drag_dropped(x);
            shell.tabs.sync();
        });
    }
    let weak_shell = Rc::downgrade(&shell);
    ui.on_workspace_context_requested(move |index, _x, _y| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        let rows = shell.tabs.workspace_menu_rows(at, false);
        shell.ui.set_open_workspace_menu(tab_menu_items(&rows));
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_workspace_sheet_menu_requested(move |index, _x, _y| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        let rows = shell.tabs.workspace_menu_rows(at, true);
        shell.ui.set_open_workspace_menu(tab_menu_items(&rows));
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_workspace_menu_picked(move |index, id| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Ok(at) = usize::try_from(index) {
            shell.workspace_menu_pick(at, id.as_str());
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_workspace_renamed(move |index, name| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Ok(at) = usize::try_from(index)
            && shell.tabs.rename_workspace(at, name.as_str())
        {
            shell.tabs.sync();
        }
    });
    // Ctrl+Alt+W closes the active workspace; Ctrl+Alt+Shift+W reopens the last closed one; Ctrl+Alt+1 to 9 switch.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_close_workspace_requested(move || {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Some(at) = shell.tabs.active_workspace() {
            shell.close_workspace(at as i32);
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_reopen_workspace_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.reopen_workspace();
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_switch_workspace_requested(move |digit| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Ok(number) = digit.as_str().parse::<usize>()
            && number >= 1
        {
            shell.switch_workspace((number - 1) as i32);
        }
    });

    // The profile menu: Profile, Settings, Give Feedback and Report Issue open as tabs. About is the overlay the window shows.
    let weak_shell = Rc::downgrade(&shell);
    ui.on_profile_clicked(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.open_tab("/profile");
        }
    });
    let weak_shell = Rc::downgrade(&shell);
    ui.on_settings_clicked(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.open_tab("/settings");
        }
    });

    wire_window_keys(&ui);

    // The command palette (Ctrl+K): the web's commands, then the files and folders the drive search finds.
    let palette_ui = ui.as_weak();
    let palette_assets = shell.assets.clone();
    {
        let ui_ref = palette_ui.clone();
        ui.on_palette_requested(move || {
            if let Some(ui) = ui_ref.upgrade() {
                PALETTE.with(|cell| {
                    let mut state = cell.borrow_mut();
                    state.hits.clear();
                    state.search = None;
                });
                ui.set_palette_query("".into());
                fill_palette(&ui, "");
                ui.set_palette_open(true);
            }
        });
    }
    {
        let (ui_ref, assets) = (palette_ui.clone(), palette_assets.clone());
        ui.on_palette_query_changed(move |query| {
            if let Some(ui) = ui_ref.upgrade() {
                // The drive hits belong to the query they were found for, so a new query drops them until its own search answers.
                PALETTE.with(|cell| cell.borrow_mut().hits.clear());
                fill_palette(&ui, &query);
                schedule_drive_search(&ui, &assets, &query);
            }
        });
    }
    {
        let ui_ref = palette_ui.clone();
        ui.on_palette_move(move |delta| {
            let Some(ui) = ui_ref.upgrade() else { return };
            let rows = ui.get_palette_rows().row_count() as i32;
            if rows == 0 {
                return;
            }
            ui.set_palette_highlight((ui.get_palette_highlight() + delta).clamp(0, rows - 1));
        });
    }
    {
        let (ui_ref, weak_shell) = (palette_ui.clone(), Rc::downgrade(&shell));
        ui.on_palette_picked(move |index| {
            // A pick on no row (an empty result, or a stale index) keeps the palette open.
            let pick = usize::try_from(index)
                .ok()
                .and_then(|i| PALETTE.with(|cell| cell.borrow().picks.get(i).cloned()));
            let Some(pick) = pick else { return };
            if let Some(ui) = ui_ref.upgrade() {
                ui.set_palette_open(false);
            }
            if let Some(shell) = weak_shell.upgrade() {
                match pick {
                    Pick::Route(route) => shell.navigate(route),
                    Pick::Drive(hit) => {
                        // The Assets page opens first, then the item is revealed in its folder.
                        shell.navigate("/assets");
                        shell.assets.reveal(&hit.drive_id, hit.folder, hit.item);
                    }
                }
            }
        });
    }
    {
        let ui_ref = palette_ui.clone();
        ui.on_palette_closed(move || {
            if let Some(ui) = ui_ref.upgrade() {
                ui.set_palette_open(false);
            }
        });
    }

    // The quick-action menu (web FloatingActionsOverlay). The to-do opens the quick modal and the Focus items open the Focus
    // card. The others open their page and then the page's add form.
    {
        let weak_shell = Rc::downgrade(&shell);
        let weak_ui = ui.as_weak();
        let quick = quick_todo.clone();
        ui.on_fab_picked(move |id| {
            let route = match id.as_str() {
                "email" => "/mail",
                "event" => "/calendar",
                "note" | "notebook" => "/notebook",
                "transaction" => "/finances/transactions",
                "income" => "/finances/incomes",
                "bill" => "/finances/bills",
                "wishlist" => "/finances/wishlist",
                "account" => "/finances/accounts",
                "watchlist" => "/watchlist",
                "canvas" => {
                    // A new canvas: the list opens, and its New canvas dialog with it.
                    if let Some(shell) = weak_shell.upgrade() {
                        shell.navigate("/canvas");
                    }
                    if let Some(ui) = weak_ui.upgrade() {
                        let canvas = ui.global::<CanvasListState>();
                        canvas.set_new_title("".into());
                        canvas.set_create_open(true);
                    }
                    return;
                }
                "asset" => {
                    // Files chosen here go to the root of the owner's drive. Assets opens after, and its listing loads then.
                    let paths = rimelight_platform::pick_files(&[], true);
                    if let Some(shell) = weak_shell.upgrade() {
                        shell.assets.upload_to_root(&paths);
                        shell.navigate("/assets");
                    }
                    return;
                }
                "todo" => {
                    quick.open();
                    return;
                }
                "focus" => {
                    if let Some(ui) = weak_ui.upgrade() {
                        let focus = ui.global::<FocusState>();
                        focus.set_focus_visible(true);
                        focus.set_metronome_visible(false);
                        focus.set_open(true);
                    }
                    return;
                }
                "metronome" => {
                    if let Some(ui) = weak_ui.upgrade() {
                        let focus = ui.global::<FocusState>();
                        focus.set_focus_visible(false);
                        focus.set_metronome_visible(true);
                        focus.set_open(true);
                    }
                    return;
                }
                _ => return,
            };
            if let Some(shell) = weak_shell.upgrade() {
                shell.navigate(route);
                shell.open_add_form(id.as_str());
            }
        });
    }
    {
        let q = quick_todo.clone();
        ui.on_quick_todo_save(move |title, category, priority, due, recurring, interval| {
            q.save(&title, &category, &priority, &due, recurring, &interval);
        });
    }
    {
        let q = quick_todo.clone();
        ui.on_quick_todo_cancel(move || q.close());
    }
    {
        // The Tasks page's "New Task" button opens the same quick modal as the quick action dial.
        let q = quick_todo.clone();
        ui.global::<TodosState>()
            .on_new_task_requested(move || q.open());
    }

    // The toast stack: the close control, the action and the exit animation drive the queue, and hover or focus pauses a
    // toast's countdown.
    {
        let (q, m) = (queue.clone(), toasts.clone());
        ui.on_toast_action(move |id| {
            q.borrow_mut().action(id);
            sync_toasts(&q.borrow(), &m);
        });
    }
    {
        let (q, m) = (queue.clone(), toasts.clone());
        ui.on_toast_close(move |id| {
            q.borrow_mut().dismiss(id);
            sync_toasts(&q.borrow(), &m);
        });
    }
    {
        let (q, m) = (queue.clone(), toasts.clone());
        ui.on_toast_exit(move |id| {
            q.borrow_mut().remove(id);
            sync_toasts(&q.borrow(), &m);
        });
    }
    {
        let q = queue.clone();
        ui.on_toast_paused(move |id, paused| {
            q.borrow_mut().set_paused(id, paused);
        });
    }

    // The Overview page's links move the shell too (its navigate callback is answered here, once).
    let weak_shell = Rc::downgrade(&shell);
    ui.global::<OverviewState>()
        .on_navigate_requested(move |route| {
            if let Some(shell) = weak_shell.upgrade() {
                shell.navigate(&route);
            }
        });

    // Canvas routes (`/canvas` and `/canvas/{id}`): the window asks which routes are canvases, a canvas (a list row, or a new
    // one) opens in the focused tab, and the canvas menu's Close canvas closes the focused tab.
    ui.on_is_canvas_route(|route| canvas_page::canvas_id_of(route.as_str()).is_some());
    ui.on_is_canvas_list_route(|route| canvas_list::list_scope_of(route.as_str()).is_some());
    {
        let weak_shell = Rc::downgrade(&shell);
        ui.on_canvas_open_route(move |route| {
            if let Some(shell) = weak_shell.upgrade() {
                shell.navigate(&route);
            }
        });
        let weak_shell = Rc::downgrade(&shell);
        ui.on_canvas_close_tab(move || {
            if let Some(shell) = weak_shell.upgrade() {
                shell.close_focused_tab();
            }
        });
        // A canvas's name (on load and rename) titles its tabs. The map is keyed by the lower-case id, as `canvas_id_of` reads it.
        let weak_shell = Rc::downgrade(&shell);
        ui.on_canvas_title_changed(move |id, title| {
            let id = id.to_lowercase();
            CANVAS_NAMES.with(|names| names.borrow_mut().insert(id, title.to_string()));
            if let Some(shell) = weak_shell.upgrade() {
                shell.tabs.retitle();
            }
        });
    }

    // The route opens: the saved workspaces come back as they were, and a start route that is not the focused page opens as a
    // new tab. With nothing saved, the start route opens as the first tab.
    let start = canonical(start).unwrap_or("/");
    if loaded {
        shell.show_active();
        if tabs.active_route().as_deref() != Some(start) {
            shell.open_new_tab(start);
        }
    } else {
        shell.navigate(start);
    }

    rimelight_platform::center_window(&ui);
    // A start hidden in the tray shows nothing; with no tray the window always shows, so nothing runs unreachable.
    let hidden =
        DESKTOP.with(Cell::get).is_some_and(|d| d.start_hidden) && TRAY_LIVE.with(Cell::get);
    if !hidden {
        ui.show()?;
    }
    // Keeps running with the window hidden; ends only on a real quit (see `close_action`).
    let result = slint::run_event_loop_until_quit();
    // The attachment preview's temporary file is removed on exit.
    inbox::close_preview();
    result
}

/// Rebuilds the shortcuts dialog from the running keymap (`rimelight_keymap::current`). Call it at startup and after the
/// bindings change (the settings rebind screen calls it).
pub fn refresh_shortcuts(ui: &AppWindow) {
    ui.set_shortcut_sections(crate::keymap::shortcut_sections());
}

/// The About overlay: the version, and the update check run on a worker thread (the check blocks on the network).
/// Window keys. The capture-phase key handler in app.slint sends each press here (`window-key`). The chord is looked up in the
/// keymap's `global` scope, and the action runs by calling the callback the Slint key handler used to call. Returns true when
/// a shortcut ran; any other key goes on to the focused control.
fn wire_window_keys(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.on_window_key(move |text, ctrl, alt, shift, meta| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        window_key(&ui, text.as_str(), ctrl, alt, shift, meta)
    });
    let weak = ui.as_weak();
    ui.on_window_key_late(move |text, ctrl, alt, shift, meta| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        window_key_late(&ui, text.as_str(), ctrl, alt, shift, meta)
    });
}

fn window_key(ui: &AppWindow, text: &str, ctrl: bool, alt: bool, shift: bool, meta: bool) -> bool {
    // Escape cancels a tab drag (Rust does nothing when no drag is running). The key goes on as before.
    if text == "\u{1b}" {
        ui.invoke_tile_drag_escaped();
    }
    let chord = press_chord(text, ctrl, alt, shift, meta, Platform::current());
    let keymap = rimelight_keymap::current();
    let Some(id) = keymap.lookup(&[crate::keymap::WINDOW_SCOPE], &chord) else {
        return false;
    };
    // While the palette is open, these keys are not shortcuts: they go on to the palette (as before).
    let palette_blocks = matches!(
        id,
        "personal.reopen-tab"
            | "personal.new-workspace"
            | "personal.close-workspace"
            | "personal.reopen-workspace"
            | "personal.back"
            | "personal.forward"
    ) || id.starts_with("personal.switch-workspace-");
    if palette_blocks && ui.get_palette_open() {
        return false;
    }
    match id {
        // Ctrl+K while the palette is open does nothing, and the key is taken.
        "personal.command-palette" => {
            if !ui.get_palette_open() {
                ui.invoke_palette_requested();
            }
        }
        "personal.show-shortcuts" => {
            // "?" types into a focused field and into the quick-add form, so it is a shortcut only when neither is open.
            if ui.get_input_focused()
                || ui.get_palette_open()
                || ui.get_quick_todo_open()
                || ui.get_phone()
            {
                return false;
            }
            ui.invoke_open_shortcuts();
        }
        "personal.quick-action" => {
            // A phone with a focused field has no quick action button, so the key does nothing there (it is still taken).
            if !(ui.get_phone() && ui.get_input_focused()) {
                ui.invoke_request_quick_menu();
            }
        }
        "personal.zoom-in" => zoom_by(ui, 10.0),
        "personal.zoom-out" => zoom_by(ui, -10.0),
        "personal.fullscreen" => {
            if !ui.get_pin_supported() {
                return false;
            }
            ui.invoke_fullscreen_clicked();
        }
        "personal.pin-on-top" => {
            if !ui.get_pin_supported() {
                return false;
            }
            ui.invoke_toggle_pin();
        }
        "personal.reopen-tab" => ui.invoke_reopen_tab_requested(),
        "personal.new-workspace" => ui.invoke_new_workspace_requested(),
        "personal.close-workspace" => ui.invoke_close_workspace_requested(),
        "personal.reopen-workspace" => ui.invoke_reopen_workspace_requested(),
        "personal.back" => ui.invoke_back_requested(),
        "personal.forward" => ui.invoke_forward_requested(),
        "personal.system-back" => {
            // Android Back: the topmost overlay closes first, then Rust steps back. With neither, the key goes on.
            return ui.invoke_close_topmost_overlay() || ui.invoke_system_back();
        }
        other => match other.strip_prefix("personal.switch-workspace-") {
            Some(digit) => ui.invoke_switch_workspace_requested(digit.into()),
            None => return false,
        },
    }
    true
}

/// The bubble-phase keys: the quick-add form closes on Escape (after its own field has had the key).
fn window_key_late(
    ui: &AppWindow,
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> bool {
    let chord = press_chord(text, ctrl, alt, shift, meta, Platform::current());
    let keymap = rimelight_keymap::current();
    let Some(id) = keymap.lookup(&[crate::keymap::QUICK_ADD_SCOPE], &chord) else {
        return false;
    };
    match id {
        "personal.cancel-quick-add" => {
            if !ui.get_quick_todo_open() {
                return false;
            }
            ui.invoke_quick_todo_cancel();
            true
        }
        _ => false,
    }
}

/// The interface zoom steps by 10 percent: up to at most 150, down to at least 50 (the slider's range).
fn zoom_by(ui: &AppWindow, step: f32) {
    let current = ui.get_zoom_percent();
    let next = if step > 0.0 {
        (current + step).min(150.0)
    } else {
        (current + step).max(50.0)
    };
    ui.set_zoom_percent(next);
    ui.set_zoom_applied(next);
    ui.invoke_zoom_changed(next);
}

fn wire_about(ui: &AppWindow, about: About) {
    // The About dialog's credit links open in the browser.
    ui.on_quit_clicked(|| std::process::exit(0));
    ui.on_open_link(|url| {
        #[cfg(not(target_arch = "wasm32"))]
        let _ = crate::platform::open_url(&url);
        #[cfg(target_arch = "wasm32")]
        let _ = crate::pages::music::open_in_tab(&url);
    });
    // The Give Feedback and Report Issue forms: each submit opens a GitHub issue in the browser and reports whether it opened.
    let weak = ui.as_weak();
    ui.on_feedback_submitted(move |kind, message| {
        let Some(ui) = weak.upgrade() else { return };
        let title = rimelight_platform::issue_title(&format!("Feedback ({kind}): {message}"));
        let opened = rimelight_platform::open_uri(&rimelight_platform::new_issue_url(
            &title, &message, "feedback",
        ));
        ui.set_feedback_status(if opened { 1 } else { 2 });
        ui.set_feedback_detail(
            if opened {
                ""
            } else {
                "Check your default browser."
            }
            .into(),
        );
    });
    let weak = ui.as_weak();
    ui.on_report_submitted(move |title, description| {
        let Some(ui) = weak.upgrade() else { return };
        let url = rimelight_platform::new_issue_url(
            &rimelight_platform::issue_title(&title),
            &description,
            "bug",
        );
        let opened = rimelight_platform::open_uri(&url);
        ui.set_report_status(if opened { 1 } else { 2 });
        ui.set_report_detail(
            if opened {
                ""
            } else {
                "Check your default browser."
            }
            .into(),
        );
    });
    ui.set_about_version(about.version.into());
    ui.set_about_can_check(about.check.is_some());
    let Some(check) = about.check else { return };
    let weak = ui.as_weak();
    ui.on_about_check_requested(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_about_checking(true);
        ui.set_about_status("Checking for updates...".into());
        let check = check.clone();
        let weak = weak.clone();
        std::thread::spawn(move || {
            let answer = check();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                ui.set_about_checking(false);
                ui.set_about_status(answer.into());
            });
        });
    });
}

/// Asks the backend what it runs and offers the update when it differs. A failed read does nothing: no prompt on a network error.
fn check_backend(flow: &Arc<BackendFlow>, api: &ApiClient) {
    let flow = flow.clone();
    api.backend_meta(move |result| {
        let Ok(meta) = result else { return };
        let weak = flow.ui.clone();
        let _ = weak.upgrade_in_event_loop(move |ui| offer_backend(&flow, &ui, meta));
    });
}

/// Shows the offer on the UI thread, unless the overlay is already open, an update runs, or the optional offer was put off.
fn offer_backend(flow: &BackendFlow, ui: &AppWindow, meta: BackendMeta) {
    if ui.get_backend_open() || flow.running.load(Ordering::SeqCst) {
        return;
    }
    let Some(offer) = backend_offer(
        meta.version.as_deref(),
        meta.build.as_deref(),
        &flow.update.build,
        &flow.update.version,
    ) else {
        return;
    };
    if offer == Offer::Optional && flow.later.load(Ordering::SeqCst) {
        return;
    }
    ui.set_backend_mandatory(offer == Offer::Required);
    ui.set_backend_stage(STAGE_PROMPT);
    ui.set_backend_open(true);
}

/// The overlay's callbacks: Update backend, Try again, Later, the confirmation's answers, and Close (which reloads the account
/// and the notices, as Reload does, without checking for an update again).
fn wire_backend(
    ui: &AppWindow,
    flow: &Arc<BackendFlow>,
    api: Arc<ApiClient>,
    mode: Arc<Mutex<Mode>>,
) {
    {
        let flow = flow.clone();
        ui.on_backend_update_clicked(move || start_backend_run(&flow));
    }
    {
        let flow = flow.clone();
        ui.on_backend_retry_clicked(move || start_backend_run(&flow));
    }
    {
        let flow = flow.clone();
        ui.on_backend_later_clicked(move || {
            flow.later.store(true, Ordering::SeqCst);
            if let Some(ui) = flow.ui.upgrade() {
                ui.set_backend_open(false);
            }
        });
    }
    {
        let flow = flow.clone();
        ui.on_backend_delete_clicked(move || answer_confirm(&flow, true));
    }
    {
        let flow = flow.clone();
        ui.on_backend_cancel_clicked(move || answer_confirm(&flow, false));
    }
    {
        let flow = flow.clone();
        ui.on_backend_close_clicked(move || {
            if let Some(ui) = flow.ui.upgrade() {
                ui.set_backend_open(false);
            }
            load_account(&flow.ui, &api, &mode);
            load_notices(&flow.ui, &api);
        });
    }
}

/// Starts the job on a worker thread (one at a time). The overlay shows each step, asks the confirmation through the window, and
/// ends in done, cancelled or failed.
fn start_backend_run(flow: &Arc<BackendFlow>) {
    if flow.running.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(ui) = flow.ui.upgrade() {
        ui.set_backend_step(0);
        ui.set_backend_stage(STAGE_BUSY);
        ui.set_backend_open(true);
    }
    let flow = flow.clone();
    std::thread::spawn(move || {
        let progress = |step: BackendStep| {
            let _ = flow
                .ui
                .upgrade_in_event_loop(move |ui| show_backend_step(&ui, step));
        };
        let confirm = |deletes: &[String]| -> bool {
            let (tx, rx) = mpsc::channel::<bool>();
            *flow.answer.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
            let lines = deletes.join("\n");
            let _ = flow
                .ui
                .upgrade_in_event_loop(move |ui| show_backend_confirm(&ui, &lines));
            // A closed channel (the window went away) counts as No.
            rx.recv().unwrap_or(false)
        };
        let result = (flow.update.run)(&progress, &confirm);
        flow.running.store(false, Ordering::SeqCst);
        let _ = flow
            .ui
            .upgrade_in_event_loop(move |ui| show_backend_result(&ui, result));
    });
}

/// Delete and update (true) or Cancel (false) answers the confirmation the worker thread waits on.
fn answer_confirm(flow: &BackendFlow, yes: bool) {
    let waiting = flow.answer.lock().unwrap_or_else(|p| p.into_inner()).take();
    if let Some(waiting) = waiting {
        let _ = waiting.send(yes);
    }
}

fn show_backend_step(ui: &AppWindow, step: BackendStep) {
    ui.set_backend_step(match step {
        BackendStep::SignIn => 0,
        BackendStep::Checking => 1,
        BackendStep::Updating => 2,
    });
    ui.set_backend_stage(STAGE_BUSY);
}

fn show_backend_confirm(ui: &AppWindow, lines: &str) {
    ui.set_backend_deletions(lines.into());
    ui.set_backend_stage(STAGE_CONFIRM);
}

fn show_backend_result(ui: &AppWindow, result: Result<BackendOutcome, String>) {
    match result {
        Ok(BackendOutcome::Updated) => ui.set_backend_stage(STAGE_DONE),
        Ok(BackendOutcome::Cancelled) => ui.set_backend_stage(STAGE_CANCELLED),
        Err(detail) => {
            ui.set_backend_detail(detail.as_str().into());
            ui.set_backend_stage(STAGE_FAILED);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn backend_offer_needs_a_different_build_that_is_not_newer_than_the_app() {
        assert_eq!(
            backend_offer(Some("0.1.0"), Some("old"), "new", "0.1.0"),
            Some(Offer::Optional)
        );
        assert_eq!(
            backend_offer(Some("0.1.0"), Some("new"), "new", "0.1.0"),
            None
        );
        // A backend newer than this app is never offered: an older copy must not downgrade it.
        assert_eq!(
            backend_offer(Some("0.2.0"), Some("old"), "new", "0.1.0"),
            None
        );
        // A backend that reports no version counts as 0.0.0; no build reported differs from the bundled one.
        assert_eq!(
            backend_offer(None, None, "new", "0.1.0"),
            Some(Offer::Optional)
        );
        assert_eq!(
            backend_offer(Some("0.1.0"), None, "new", "0.1.0"),
            Some(Offer::Optional)
        );
    }

    /// The rail has one item per domain, the first domain opens Overview and the last (Admin) opens the audit log. The palette
    /// has the web's 22 entries.
    pub(crate) fn scenario() {
        assert_eq!(Domain::ALL[0].first_route(), Some("/"));
        assert_eq!(
            Domain::ALL
                .last()
                .and_then(|domain| domain.rows().last())
                .map(|link| link.route),
            Some("/admin/audit")
        );
        assert_eq!(COMMANDS.len(), 22);
    }

    /// Reading a route asks `canvas_ui` whether it is a canvas, which panics until the app's route scheme is set (the window
    /// build does that at start-up). Setting it again is a no-op.
    fn set_route_scheme() {
        canvas_ui::set_route_scheme(canvas_ui::RouteScheme::Personal);
    }

    #[test]
    fn shell_screens_are_routes_and_nav_rows_are_not_shell_screens() {
        set_route_scheme();
        assert_eq!(canonical("/profile"), Some("/profile"));
        assert_eq!(canonical("/report"), Some("/report"));
        assert_eq!(canonical("/finances/bills"), Some("/finances/bills"));
        assert_eq!(canonical("/nope"), None);
        assert_eq!(title_of("/settings"), Some("Settings"));
        assert_eq!(title_of("/finances/bills"), Some("Bills"));
    }

    #[test]
    fn a_copied_link_opens_the_route_it_names() {
        set_route_scheme();
        assert_eq!(
            link_for("/finances/bills"),
            "rimelight-personal://finances/bills"
        );
        assert_eq!(
            route_from_link(&link_for("/finances/bills")).as_deref(),
            Some("/finances/bills")
        );
        assert_eq!(
            route_from_link("rimelight-personal://"),
            Some("/".to_owned())
        );
        assert_eq!(route_from_link("https://example.com/finances"), None);
    }
}
