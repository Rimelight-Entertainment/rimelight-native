//! The app shell's Rust side, on the shared shell models of `rimelight_shell` (the same ones Rimelight Space and Personal use): the
//! tabs, the back and forward history, the tile groups, the workspaces and their saving. It fills the rail (Home and the Tales), the
//! side bar, the tab menus and the command palette (Ctrl+K), and it keeps the player's settings.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak as RcWeak};
use std::time::Duration;

use companion_core::Language;
use companion_core::nav::{Area, Route, selected_row, side_bar};
use companion_core::store::{SERVER, SERVER_ENV, Settings, Store as ContentStore};
use rimelight_keymap::{Platform, press_chord};
use rimelight_shell::routes::Routes;
use rimelight_shell::tabs::{PageTab, PageTabs, StripMenu, TabMenuRow, action, reopen_shortcut};
use rimelight_shell::tile_drop::{self, Hit, Plan, Zone};
use rimelight_shell::tiles::{
    Edge, GROUP_CAP, GroupId, GroupRect, HandleRect, Orientation, TileLayout,
};
use rimelight_shell::workspace::{
    FileStore, MemoryStore, Saver, Store, Workspaces, app_data_folder, startup,
};
use rimelight_ui_kit::theme::Mode;
use rimelight_ui_kit::toast::{Record, Toast, ToastQueue, Tone, sync_model, take_announced};
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use slint::winit_030::{WinitWindowAccessor, winit::window::WindowLevel};
use slint::{
    CloseRequestResponse, ComponentHandle as _, Model as _, ModelRc, SharedString, Timer,
    TimerMode, VecModel,
};

use crate::generated::{
    AppWindow, BreadcrumbItem, CheckState, CommandItem, Companion, Icons, MenuItem, MenuItemKind,
    RailItem, SettingsState, SidebarItem, SidebarItemKind, TabStripItem, TileGroup, TileHandle,
    ToastItem, UiPalette,
};
use crate::{decks, pages, theme};

/// The countdown step of the toast timer, in milliseconds. One timer drives every toast.
const TICK_MS: u64 = 100;

/// The width of a bar between two tile groups, in logical pixels.
const TILE_HANDLE: f32 = 6.0;

/// How long after the last change the workspaces and the settings are saved, so a burst of changes writes once.
const SAVE_DELAY: Duration = Duration::from_secs(1);

/// The app's folder under the app data folder: the workspaces, the settings, the keyboard shortcuts and the game's content.
pub(crate) const APP_FOLDER: &str = "rimelight-companion";

/// The scheme of a page's copied link: `rimelight-companion://db/items/apple` for `/db/items/apple`.
const LINK_SCHEME: &str = "rimelight-companion://";

/// The first areas of the rail are the phone's tabs; the rest sit under More.
const PHONE_TABS: usize = 4;

/// The most pages a search lists.
const FOUND: usize = 30;

/// The link of `route`, as Copy link writes it.
fn link_for(route: &str) -> String {
    format!("{LINK_SCHEME}{}", route.trim_matches('/'))
}

/// The route a copied link opens. `None` when `link` isn't one of this app's.
pub fn route_from_link(link: &str) -> Option<String> {
    let rest = link.strip_prefix(LINK_SCHEME)?;
    Some(format!("/{}", rest.trim_matches('/')))
}

/// The title of `route`. `None` for a route with no page.
fn title_of(route: &str) -> Option<String> {
    let route = Route::parse(route)?;
    Some(pages::title(&route))
}

fn icon_of(route: &str) -> &'static str {
    let route = Route::parse(route);
    route.map_or("file-text", |route| {
        pages::with_library(|library, _| route.icon(library))
    })
}

/// The breadcrumbs of `route`, and where each one leads.
fn crumbs_of(route: &str) -> Vec<(String, Route)> {
    let route = Route::parse(route);
    route.map_or_else(Vec::new, |route| {
        let mut crumbs = pages::with_library(|library, language| route.crumbs(library, language));
        if let Some((label, last)) = crumbs.last_mut() {
            *label = pages::title(last);
        }
        crumbs
    })
}

/// The routes of the shell, as the shared models see them.
#[derive(Clone, Copy, Default, Debug)]
pub struct CompanionRoutes;

impl Routes for CompanionRoutes {
    type Area = Area;
    const HOME_ROUTE: &'static str = "/";
    const HOME_AREA: Area = Area::Home;

    fn title(route: &str) -> Option<String> {
        title_of(route)
    }

    fn area_id(area: Area) -> &'static str {
        area.id()
    }

    fn area_from_id(id: &str) -> Option<Area> {
        Area::from_id(id)
    }
}

/// The strip item of a page tab.
fn tab_item(tab: &PageTab) -> TabStripItem {
    TabStripItem {
        label: tab.title.as_str().into(),
        short_label: short_label(&tab.title),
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
    workspaces: RefCell<Workspaces<CompanionRoutes>>,
    /// The focused group's page tab strip (`open-tabs`).
    open: Rc<VecModel<TabStripItem>>,
    /// The workspace strip (`workspace-tabs`).
    workspace_model: Rc<VecModel<TabStripItem>>,
    /// The tile groups of the active workspace (`tile-groups`).
    groups: Rc<VecModel<TileGroup>>,
    /// The page tab model of each group, by group id, kept for the life of the group (see `group_tab_model`).
    group_tabs: RefCell<HashMap<i32, Rc<VecModel<TabStripItem>>>>,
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
    fn new(ui: &AppWindow, workspaces: Workspaces<CompanionRoutes>, saver: Saver) -> Rc<Self> {
        let open = Rc::new(VecModel::<TabStripItem>::default());
        let workspace_model = Rc::new(VecModel::<TabStripItem>::default());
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
    fn edit<T>(&self, f: impl FnOnce(&mut PageTabs<CompanionRoutes>) -> T) -> Option<T> {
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
    fn group_tab_model(&self, id: i32) -> Rc<VecModel<TabStripItem>> {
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
        change: impl FnOnce(&mut Workspaces<CompanionRoutes>) -> bool,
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
    /// Re-reads the page tab titles from the routes (the game's content came, or the language is another one) and shows them in the strip.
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
        let mut focused_rows: Vec<TabStripItem> = Vec::new();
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
                    let items: Vec<TabStripItem> = pages.pages.iter().map(tab_item).collect();
                    let tabs_model = self.group_tab_model(rect.id.0 as i32);
                    replace_rows(&tabs_model, items.clone());
                    let route = pages.active_route().unwrap_or_default();
                    let crumbs_model = self.group_crumb_model(rect.id.0 as i32);
                    let crumb_rows: Vec<BreadcrumbItem> = crumbs_of(&route)
                        .into_iter()
                        .map(|(label, _)| BreadcrumbItem {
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
        let rows: Vec<TabStripItem> = (0..workspaces.len())
            .map(|at| {
                let name = workspaces.display_name(at).unwrap_or_default();
                TabStripItem {
                    short_label: short_label(&name),
                    label: name.as_str().into(),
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
    /// Copies the link of `route` to the clipboard (through the window's writer) and shows the toast. The player's own decks
    /// are only on this computer, so one is copied as its code.
    fn copy(&self, ui: &AppWindow, route: &str) {
        if matches!(Route::parse(route), Some(Route::Deck(_))) {
            decks::copy_code(ui, route);
            return;
        }
        ui.invoke_copy_text(link_for(route).into());
        let mut queue = self.queue.borrow_mut();
        queue.show(Toast::new(
            Tone::Success,
            pages::language().pick("Link copied", "Link copiado"),
            "Close",
        ));
        sync_toasts(&queue, &self.toasts);
    }
}

/// The window with its tabs. The timers stop when they are dropped, so they live here.
pub struct Shell {
    ui: AppWindow,
    tabs: Rc<Tabs>,
    copier: LinkCopier,
    _timers: [Timer; 2],
}

impl Shell {
    /// Opens `route` in the focused tab: the route is pushed onto that tab's history, and the page's data loads.
    pub fn navigate(&self, route: &str) {
        let Some(title) = title_of(route) else {
            return;
        };
        self.tabs.navigate(route, &title);
        self.show_active();
    }

    /// Opens `route` in a new tab, which becomes the focused one.
    fn open_new_tab(&self, route: &str) {
        let Some(title) = title_of(route) else {
            return;
        };
        self.tabs.open_new_tab(route, &title);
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
    fn change_workspaces(&self, change: impl FnOnce(&mut Workspaces<CompanionRoutes>) -> bool) {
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
        show_route(&self.ui, &route);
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
}

/// The rail, the phone's tabs with More, and the areas under More, in the app's language.
fn fill_rail(ui: &AppWindow) {
    let icons = ui.global::<Icons>();
    let item = |label: &str, icon: &str| RailItem {
        label: label.into(),
        icon: icons.invoke_icon_for(icon.into()),
    };
    let areas = Area::ALL.map(|area| item(area.title(pages::language()), area.icon()));
    let (tabs, more) = areas.split_at(PHONE_TABS);
    let mut tabs = tabs.to_vec();
    tabs.push(item(pages::language().pick("More", "Mais"), "ellipsis"));
    ui.set_tab_items(ModelRc::new(VecModel::from(tabs)));
    ui.set_more_areas(ModelRc::new(VecModel::from(more.to_vec())));
    ui.set_rail_items(ModelRc::new(VecModel::from(areas.to_vec())));
}

/// Shows `route` in the window: its title, the area that owns it on the rail, and that area's side bar with the row of the route
/// highlighted. A page whose area isn't known yet (the content isn't here) keeps the area that is shown.
fn show_route(ui: &AppWindow, route: &str) {
    let Some(route) = Route::parse(route) else {
        return;
    };
    let shown = usize::try_from(ui.get_shell_area()).unwrap_or(0);
    let (area, selected) = pages::with_library(|library, language| {
        ui.set_route(route.path().into());
        ui.set_page_title(pages::title(&route).into());
        let area = route.area(library);
        let area = area.unwrap_or(*Area::ALL.get(shown).unwrap_or(&Area::Home));
        let rows = side_bar(area, language);
        ui.set_sidebar_title(area.title(language).into());
        ui.set_sidebar_icon(area.icon().into());
        let selected = selected_row(&rows, &route, library);
        let rows = rows.into_iter().map(|row| SidebarItem {
            label: row.label.into(),
            icon: row.icon.into(),
            kind: SidebarItemKind::Page,
            ..Default::default()
        });
        ui.set_sidebar_rows(ModelRc::new(VecModel::from(rows.collect::<Vec<_>>())));
        (area, selected)
    });
    let index = Area::ALL.iter().position(|a| *a == area).unwrap_or(0);
    ui.set_shell_area(index as i32);
    ui.set_tab_selected(if index < PHONE_TABS { index as i32 } else { -1 });
    ui.set_sidebar_selected(selected.map_or(-1, |row| row as i32));
}

/// Fills the palette: the pages of the game that `query` finds, then the app's own pages with it in their name. A row's value is
/// its route.
fn fill_palette(ui: &AppWindow, query: &str) {
    let language = pages::language();
    let row = |label: String, detail: String, icon: &str, route: String, group: &str| CommandItem {
        value: route.as_str().into(),
        label: label.into(),
        icon: icon.into(),
        description: detail.into(),
        group: group.into(),
        ..Default::default()
    };
    let game = language.pick("In the game", "No jogo");
    let found = pages::search(query, FOUND).into_iter();
    let mut rows: Vec<CommandItem> = found
        .map(|found| row(found.name, found.detail, found.icon, found.route, game))
        .collect();
    let go = language.pick("Go to", "Ir para");
    let needle = companion_core::pack::fold(query.trim());
    for area in Area::ALL {
        for link in side_bar(area, language) {
            let title = area.title(language);
            let name = companion_core::pack::fold(&format!("{title} {}", link.label));
            if name.contains(&needle) {
                rows.push(row(
                    link.label,
                    title.to_owned(),
                    link.icon,
                    link.route.path(),
                    go,
                ));
            }
        }
    }
    ui.set_palette_rows(ModelRc::new(VecModel::from(rows)));
}

/// The settings with the folder they are saved in. A change is saved a second after the last one.
struct Prefs {
    settings: RefCell<Settings>,
    folder: Option<PathBuf>,
    timer: Timer,
}

impl Prefs {
    fn change(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        change(&mut self.settings.borrow_mut());
        let me = Rc::downgrade(self);
        self.timer
            .start(TimerMode::SingleShot, SAVE_DELAY, move || {
                if let Some(me) = me.upgrade() {
                    me.save();
                }
            });
    }

    fn save(&self) {
        self.timer.stop();
        if let Some(folder) = &self.folder
            && let Err(reason) = self.settings.borrow().save(folder)
        {
            rimelight_platform::log_line(&format!("the settings were not saved: {reason}"));
        }
    }
}

fn mode_of(name: &str) -> Mode {
    match name {
        "light" => Mode::Light,
        "dark" => Mode::Dark,
        _ => Mode::System,
    }
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Light => "light",
        Mode::Dark => "dark",
        Mode::System => "system",
    }
}

/// Applies the language: the window's own texts, the shared parts' texts, the game's content, and the rail.
fn apply_language(ui: &AppWindow, language: Language) {
    let portuguese = language == Language::Portuguese;
    // The bundled translation is picked by its locale; "" is the source language (English).
    let _ = slint::select_bundled_translation(if portuguese { "pt-BR" } else { "" });
    theme::style::install_ui_strings(ui, portuguese);
    ui.set_language_index(i32::from(portuguese));
    ui.global::<SettingsState>()
        .set_language(language.code().into());
    pages::set_language(ui, language);
    fill_rail(ui);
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

/// Brings the toast model in line with the queue's visible toasts, newest first.
fn sync_toasts(queue: &ToastQueue, model: &VecModel<ToastItem>) {
    let rows: Vec<ToastItem> = queue.visible().into_iter().map(toast_entry).collect();
    sync_model(model, &rows, |row| row.id.to_string());
}

fn toast_entry(record: &Record) -> ToastItem {
    ToastItem {
        id: record.id.as_str().into(),
        color: toast_color(record.tone),
        // Slint counts the toast down (0 keeps it until it is closed).
        duration: record.duration_ms as i32,
        dismissible: true,
        title: record.title.as_str().into(),
        description: record.description.as_str().into(),
        icon: record.icon.as_deref().unwrap_or_default().into(),
        action_label: record.action_label.as_deref().unwrap_or_default().into(),
        aria_label: record.close_label.as_str().into(),
    }
}

/// The intent colour of a toast (`UiPalette`: danger is the error colour).
fn toast_color(tone: Tone) -> UiPalette {
    match tone {
        Tone::Neutral => UiPalette::Neutral,
        Tone::Success => UiPalette::Success,
        Tone::Warning => UiPalette::Warning,
        Tone::Danger => UiPalette::Error,
        Tone::Info => UiPalette::Info,
    }
}

/// Menus of Windows itself take the app's choice (1 like Windows, 2 dark, 3 light).
fn sync_menu_theme(mode: Mode) {
    rimelight_platform::set_menu_theme(match mode {
        Mode::System => 1,
        Mode::Dark => 2,
        Mode::Light => 3,
    });
}

/// Sets the theme: the window's colours, the status bar button, and the choice in the settings.
fn apply_theme(ui: &AppWindow, mode: Mode) {
    theme::set_mode(ui, mode);
    sync_menu_theme(mode);
    ui.set_theme_label(theme_label(mode).into());
    ui.set_theme_icon(theme_icon(mode).into());
    ui.global::<SettingsState>()
        .set_theme(mode_name(mode).into());
}

fn apply_zoom(ui: &AppWindow, percent: f32) {
    ui.set_zoom_percent(percent);
    ui.set_zoom_applied(percent);
    ui.global::<SettingsState>()
        .set_zoom(format!("{percent:.0}").into());
}

/// How the app starts.
pub struct Start {
    /// The page to open. Without one the tabs come back as they were.
    pub route: Option<String>,
    /// A theme for this run in place of the saved one.
    pub theme: Option<Mode>,
    pub version: &'static str,
}

/// Whether `route` is a page of this app.
pub fn is_route(route: &str) -> bool {
    Route::parse(route).is_some()
}

/// Opens the window and runs until it closes.
pub fn run(start: Start) -> Result<(), slint::PlatformError> {
    crate::keymap::load();
    let ui = AppWindow::new()?;
    crate::keymap::wire_settings(&ui);
    // One running copy: a later start shows this window and exits. A copy on another server is for development and runs beside it.
    let server = std::env::var(SERVER_ENV).unwrap_or_else(|_| SERVER.to_owned());
    #[cfg(windows)]
    let _instance = if server == SERVER {
        let weak = ui.as_weak();
        let show = move || {
            let _ = weak.upgrade_in_event_loop(|ui| {
                let _ = ui.show();
                rimelight_platform::focus_window(ui.window());
            });
        };
        match rimelight_platform::acquire_single_instance("RimelightCompanion", true, show) {
            Ok(Some(guard)) => Some(guard),
            Ok(None) => return Ok(()),
            Err(reason) => {
                rimelight_platform::log_line(&format!("single instance: {reason}"));
                None
            }
        }
    } else {
        None
    };
    ui.set_mac_keys(cfg!(target_os = "macos"));
    refresh_shortcuts(&ui);
    wire_about(&ui, start.version);

    let folder = app_data_folder(APP_FOLDER);
    let settings = folder.as_deref().map(Settings::load).unwrap_or_default();
    let prefs = Rc::new(Prefs {
        settings: RefCell::new(settings.clone()),
        folder: folder.clone(),
        timer: Timer::default(),
    });
    let mode = Rc::new(Cell::new(
        start.theme.unwrap_or_else(|| mode_of(&settings.theme)),
    ));
    apply_theme(&ui, mode.get());
    apply_zoom(&ui, settings.zoom.clamp(50.0, 150.0));
    apply_language(&ui, Language::from_code(&settings.language));

    // The toasts. The timer drives their countdown and takes the ones announced elsewhere.
    let queue = Rc::new(RefCell::new(ToastQueue::default()));
    let toasts = Rc::new(VecModel::<ToastItem>::default());
    ui.set_toasts(ModelRc::new(toasts.clone()));
    let toast_timer = Timer::default();
    {
        let (queue, toasts) = (queue.clone(), toasts.clone());
        toast_timer.start(
            TimerMode::Repeated,
            Duration::from_millis(TICK_MS),
            move || {
                let mut queue = queue.borrow_mut();
                for toast in take_announced() {
                    queue.show(toast);
                }
                sync_toasts(&queue, &toasts);
            },
        );
    }
    {
        let (queue, toasts) = (queue.clone(), toasts.clone());
        ui.on_toast_action(move |id| {
            queue.borrow_mut().action(&id);
            sync_toasts(&queue.borrow(), &toasts);
        });
    }
    {
        let (queue, toasts) = (queue.clone(), toasts.clone());
        ui.on_toast_exit(move |id| {
            queue.borrow_mut().remove(&id);
            sync_toasts(&queue.borrow(), &toasts);
        });
    }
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

    let store: Rc<dyn Store> = match FileStore::in_app_data(APP_FOLDER) {
        Some(store) => Rc::new(store),
        None => Rc::new(MemoryStore::default()),
    };
    let (workspaces, saver, loaded) = startup::<CompanionRoutes>(store);
    let tabs = Tabs::new(&ui, workspaces, saver);
    let shell = Rc::new(Shell {
        ui: ui.clone_strong(),
        tabs: tabs.clone(),
        copier: LinkCopier { queue, toasts },
        _timers: [toast_timer, clock],
    });
    // The utility language (`Ui`, `Router`), once per window. A Router link opens in the focused tab.
    let weak_shell = Rc::downgrade(&shell);
    theme::style::install_ui(&ui, move |href| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.navigate(href);
        }
    });
    wire_settings(&ui, &shell, &prefs, &mode);
    wire_window(&ui);
    wire_navigation(&ui, &shell);
    wire_tabs(&ui, &shell, &tabs);
    wire_palette(&ui, &shell);
    wire_window_keys(&ui);
    {
        let (tabs, prefs) = (tabs.clone(), prefs.clone());
        ui.window().on_close_requested(move || {
            tabs.flush();
            prefs.save();
            let _ = slint::quit_event_loop();
            CloseRequestResponse::HideWindow
        });
    }
    {
        let (tabs, prefs) = (Rc::downgrade(&tabs), prefs.clone());
        ui.on_quit_clicked(move || {
            if let Some(tabs) = tabs.upgrade() {
                tabs.flush();
            }
            prefs.save();
            let _ = slint::quit_event_loop();
        });
    }

    // The content: the kept one shows at once. New content can bring other titles.
    let folder = folder.unwrap_or_else(|| std::env::temp_dir().join(APP_FOLDER));
    let weak_shell = Rc::downgrade(&shell);
    let (open, renamed) = (weak_shell.clone(), weak_shell.clone());
    decks::start(
        &ui,
        &folder,
        move |route| {
            if let Some(shell) = open.upgrade() {
                shell.navigate(route);
            }
        },
        move || {
            if let Some(shell) = renamed.upgrade() {
                shell.tabs.retitle();
                shell.show_active();
            }
        },
    );
    pages::start(&ui, ContentStore::new(&folder, &server), move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.tabs.retitle();
            shell.show_active();
        }
    });

    // The saved workspaces come back as they were. A start page that isn't the focused one opens as a new tab.
    let route = start.route.filter(|route| is_route(route));
    if loaded {
        tabs.retitle();
        shell.show_active();
        if let Some(route) = route.filter(|route| tabs.active_route().as_ref() != Some(route)) {
            shell.open_new_tab(&route);
        }
    } else {
        shell.navigate(route.as_deref().unwrap_or("/"));
    }
    rimelight_platform::center_window(&ui);
    ui.show()?;
    slint::run_event_loop_until_quit()
}

/// The theme, the language and the zoom: the status bar and the Settings dialog both change them.
fn wire_settings(ui: &AppWindow, shell: &Rc<Shell>, prefs: &Rc<Prefs>, mode: &Rc<Cell<Mode>>) {
    let state = ui.global::<SettingsState>();
    let set_theme = {
        let (weak, prefs, mode) = (ui.as_weak(), prefs.clone(), mode.clone());
        Rc::new(move |next: Mode| {
            let Some(ui) = weak.upgrade() else { return };
            mode.set(next);
            apply_theme(&ui, next);
            prefs.change(|settings| settings.theme = mode_name(next).to_owned());
        })
    };
    {
        let (set, mode) = (set_theme.clone(), mode.clone());
        ui.on_theme_clicked(move || set(next_mode(mode.get())));
    }
    state.on_theme_picked(move |name| set_theme(mode_of(&name)));

    let set_zoom = {
        let (weak, prefs) = (ui.as_weak(), prefs.clone());
        Rc::new(move |percent: f32| {
            let Some(ui) = weak.upgrade() else { return };
            apply_zoom(&ui, percent);
            prefs.change(|settings| settings.zoom = percent);
        })
    };
    {
        let set = set_zoom.clone();
        ui.on_zoom_changed(move |percent| set(percent));
    }
    state.on_zoom_picked(move |percent| {
        if let Ok(percent) = percent.parse() {
            set_zoom(percent);
        }
    });

    let set_language = {
        let (weak, prefs) = (Rc::downgrade(shell), prefs.clone());
        Rc::new(move |language: Language| {
            let Some(shell) = weak.upgrade() else { return };
            apply_language(&shell.ui, language);
            shell.tabs.retitle();
            shell.show_active();
            prefs.change(|settings| settings.language = language.code().to_owned());
        })
    };
    {
        let set = set_language.clone();
        ui.on_language_picked(move |index| {
            set(match index {
                1 => Language::Portuguese,
                _ => Language::English,
            });
        });
    }
    state.on_language_picked(move |code| set_language(Language::from_code(&code)));

    let weak = ui.as_weak();
    ui.on_settings_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_open_settings();
        }
    });
}

/// Full screen, and the pin that keeps the window above the others.
fn wire_window(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.on_fullscreen_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            let window = ui.window();
            window.set_fullscreen(!window.is_fullscreen());
        }
    });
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
}

/// The rail, the side bar, the breadcrumbs, the phone's tabs, and the links in the pages.
fn wire_navigation(ui: &AppWindow, shell: &Rc<Shell>) {
    fn area_at(index: i32) -> Option<Area> {
        Area::ALL.get(usize::try_from(index).ok()?).copied()
    }
    /// The route of row `index` of the side bar that is shown.
    fn row_at(ui: &AppWindow, index: i32) -> Option<String> {
        let rows = side_bar(area_at(ui.get_shell_area())?, pages::language());
        Some(rows.get(usize::try_from(index).ok()?)?.route.path())
    }
    let open_area = {
        let weak = Rc::downgrade(shell);
        Rc::new(move |index: i32| {
            if let (Some(shell), Some(area)) = (weak.upgrade(), area_at(index)) {
                shell.navigate(&area.first(pages::language()).path());
            }
        })
    };
    {
        let open = open_area.clone();
        ui.on_rail_activated(move |index| open(index));
    }
    {
        let open = open_area.clone();
        ui.on_more_area_activated(move |index| open(index + PHONE_TABS as i32));
    }
    let weak = ui.as_weak();
    ui.on_tab_activated(move |index| {
        if index < PHONE_TABS as i32 {
            open_area(index);
        } else if let Some(ui) = weak.upgrade() {
            ui.set_more_view(true);
            ui.set_drawer_open(true);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.on_sidebar_activated(move |index| {
        if let Some(shell) = weak.upgrade()
            && let Some(route) = row_at(&shell.ui, index)
        {
            shell.navigate(&route);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.on_sidebar_opened_in_new_tab(move |index| {
        if let Some(shell) = weak.upgrade()
            && let Some(route) = row_at(&shell.ui, index)
        {
            shell.open_new_tab(&route);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.on_crumb_activated(move |index| {
        let Some(shell) = weak.upgrade() else { return };
        let crumbs = crumbs_of(&shell.tabs.active_route().unwrap_or_default());
        if let Some((_, route)) = usize::try_from(index).ok().and_then(|at| crumbs.get(at)) {
            shell.navigate(&route.path());
        }
    });
    let global = ui.global::<Companion>();
    let weak = Rc::downgrade(shell);
    global.on_open(move |route| {
        if let Some(shell) = weak.upgrade() {
            shell.navigate(&route);
        }
    });
    let weak = Rc::downgrade(shell);
    global.on_open_link(move |address| {
        if let Some(shell) = weak.upgrade() {
            shell.navigate(&Route::Page(address.to_string()).path());
        }
    });
    // Android's Back, after the overlays: the focused tab steps back. False when it can't, so the system goes on.
    let weak = Rc::downgrade(shell);
    ui.on_system_back(move || {
        let Some(shell) = weak.upgrade() else {
            return false;
        };
        let can = shell.tabs.edit(|pages| pages.can_back()) == Some(true);
        if can {
            shell.back();
        }
        can
    });
}

/// The command palette (Ctrl+K): the game's pages and the app's own.
fn wire_palette(ui: &AppWindow, shell: &Rc<Shell>) {
    let weak = ui.as_weak();
    ui.on_palette_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_palette_query("".into());
            fill_palette(&ui, "");
            ui.set_palette_open(true);
        }
    });
    let weak = ui.as_weak();
    ui.global::<Companion>().on_search(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_palette_requested();
        }
    });
    let weak = ui.as_weak();
    ui.on_palette_query_changed(move |query| {
        if let Some(ui) = weak.upgrade() {
            fill_palette(&ui, &query);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.on_palette_picked(move |route| {
        // A pick on no row keeps the palette open.
        if let Some(shell) = weak.upgrade()
            && is_route(&route)
            && !route.is_empty()
        {
            shell.ui.set_palette_open(false);
            shell.navigate(&route);
        }
    });
    let weak = ui.as_weak();
    ui.on_palette_closed(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_palette_open(false);
        }
    });
}

/// Rebuilds the shortcuts dialog from the running keymap, at the start and after the player changes a shortcut.
pub fn refresh_shortcuts(ui: &AppWindow) {
    ui.set_shortcut_sections(crate::keymap::shortcut_sections());
}

/// The tab row, the tile groups with their tabs and menus, and the workspaces.
fn wire_tabs(ui: &AppWindow, shell: &Rc<Shell>, tabs: &Rc<Tabs>) {
    // Back and forward (the tab row's buttons, Alt+Left and Right, Ctrl+[ and Ctrl+], and mouse buttons 4 and 5).
    let weak_shell = Rc::downgrade(shell);
    ui.on_back_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.back();
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_forward_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.forward();
        }
    });

    // The tile groups: a click focuses a group, a tab's press activates or closes it, and the page area's size lays them out.
    let weak_shell = Rc::downgrade(shell);
    ui.on_tile_group_focused(move |group| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.focus_group(group);
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_tile_tab_activated(move |group, index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.select_tab(group, index);
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_tile_tab_closed(move |group, index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.close_tab(group, index);
        }
    });
    // A right press on a tab: its group is focused and the tab menu is filled for that tab (the markup opens it at the pointer).
    let weak_shell = Rc::downgrade(shell);
    ui.on_tile_tab_context_requested(move |group, index, _x, _y| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let rows = shell.tab_menu_rows(group, index);
        shell.ui.set_open_tab_menu(tab_menu_items(&rows));
    });
    // A drag of a bar between groups resizes the split behind it.
    {
        let weak_shell = Rc::downgrade(shell);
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
        let weak_shell = Rc::downgrade(shell);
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
        let weak_shell = Rc::downgrade(shell);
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
        let weak_shell = Rc::downgrade(shell);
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
    let weak_shell = Rc::downgrade(shell);
    ui.on_open_tab_menu_picked(move |index, id| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Ok(at) = usize::try_from(index) {
            shell.tab_menu_pick(at, id.as_str());
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_share_menu_picked(move |id| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.share_pick(id.as_str());
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_page_menu_picked(move |id| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.page_menu_pick(id.as_str());
        }
    });
    // Ctrl+Alt+Shift+T (Cmd+Option+Shift+T on macOS) reopens the last closed tab.
    let weak_shell = Rc::downgrade(shell);
    ui.on_reopen_tab_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.reopen_tab();
        }
    });

    // The workspace strip: a click opens that workspace, its X closes it, "+" opens a new one on Home, and a right press (or the
    // sheet row's "more") fills the workspace menu. A tab dragged in the strip moves the workspace.
    let weak_shell = Rc::downgrade(shell);
    ui.on_workspace_activated(move |index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.switch_workspace(index);
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_workspace_closed(move |index| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.close_workspace(index);
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_new_workspace_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.new_workspace();
        }
    });
    {
        let weak_shell = Rc::downgrade(shell);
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
        let weak_shell = Rc::downgrade(shell);
        ui.on_workspace_drag_dropped(move |_index, x, _y| {
            let Some(shell) = weak_shell.upgrade() else {
                return;
            };
            shell.tabs.workspace_drag_dropped(x);
            shell.tabs.sync();
        });
    }
    let weak_shell = Rc::downgrade(shell);
    ui.on_workspace_context_requested(move |index, _x, _y| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        let rows = shell.tabs.workspace_menu_rows(at, false);
        shell.ui.set_open_workspace_menu(tab_menu_items(&rows));
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_workspace_sheet_menu_requested(move |index, _x, _y| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        let at = usize::try_from(index).unwrap_or(usize::MAX);
        let rows = shell.tabs.workspace_menu_rows(at, true);
        shell.ui.set_open_workspace_menu(tab_menu_items(&rows));
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_workspace_menu_picked(move |index, id| {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Ok(at) = usize::try_from(index) {
            shell.workspace_menu_pick(at, id.as_str());
        }
    });
    let weak_shell = Rc::downgrade(shell);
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
    let weak_shell = Rc::downgrade(shell);
    ui.on_close_workspace_requested(move || {
        let Some(shell) = weak_shell.upgrade() else {
            return;
        };
        if let Some(at) = shell.tabs.active_workspace() {
            shell.close_workspace(at as i32);
        }
    });
    let weak_shell = Rc::downgrade(shell);
    ui.on_reopen_workspace_requested(move || {
        if let Some(shell) = weak_shell.upgrade() {
            shell.reopen_workspace();
        }
    });
    let weak_shell = Rc::downgrade(shell);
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
}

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
        "companion.reopen-tab"
            | "companion.new-workspace"
            | "companion.close-workspace"
            | "companion.reopen-workspace"
            | "companion.back"
            | "companion.forward"
    ) || id.starts_with("companion.switch-workspace-");
    if palette_blocks && ui.get_palette_open() {
        return false;
    }
    match id {
        // Ctrl+K while the palette is open does nothing, and the key is taken.
        "companion.command-palette" => {
            if !ui.get_palette_open() {
                ui.invoke_palette_requested();
            }
        }
        "companion.show-shortcuts" => {
            // "?" types into a focused field, so it is a shortcut only when none has focus.
            if ui.get_input_focused() || ui.get_palette_open() || ui.get_phone() {
                return false;
            }
            ui.invoke_open_shortcuts();
        }
        "companion.zoom-in" => zoom_by(ui, 10.0),
        "companion.zoom-out" => zoom_by(ui, -10.0),
        "companion.fullscreen" => {
            if !ui.get_pin_supported() {
                return false;
            }
            ui.invoke_fullscreen_clicked();
        }
        "companion.pin-on-top" => {
            if !ui.get_pin_supported() {
                return false;
            }
            ui.invoke_toggle_pin();
        }
        "companion.reopen-tab" => ui.invoke_reopen_tab_requested(),
        "companion.new-workspace" => ui.invoke_new_workspace_requested(),
        "companion.close-workspace" => ui.invoke_close_workspace_requested(),
        "companion.reopen-workspace" => ui.invoke_reopen_workspace_requested(),
        "companion.back" => ui.invoke_back_requested(),
        "companion.forward" => ui.invoke_forward_requested(),
        "companion.system-back" => {
            // Android Back: the topmost overlay closes first, then Rust steps back. With neither, the key goes on.
            return ui.invoke_close_topmost_overlay() || ui.invoke_system_back();
        }
        other => match other.strip_prefix("companion.switch-workspace-") {
            Some(digit) => ui.invoke_switch_workspace_requested(digit.into()),
            None => return false,
        },
    }
    true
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

/// The About dialog, and the feedback and report forms, which open a GitHub issue in the browser.
fn wire_about(ui: &AppWindow, version: &str) {
    ui.set_about_version(version.into());
    ui.on_open_link(|url| {
        rimelight_platform::open_uri(&url);
    });
    fn open_issue(title: &str, body: &str, label: &str) -> (i32, SharedString) {
        let title = rimelight_platform::issue_title(title);
        let url = rimelight_platform::new_issue_url(&title, body, label);
        match rimelight_platform::open_uri(&url) {
            true => (1, SharedString::default()),
            false => (2, "Check your default browser.".into()),
        }
    }
    let weak = ui.as_weak();
    ui.on_feedback_submitted(move |kind, message| {
        let Some(ui) = weak.upgrade() else { return };
        let title = format!("Companion feedback ({kind}): {message}");
        let (status, detail) = open_issue(&title, &message, "feedback");
        ui.set_feedback_status(status);
        ui.set_feedback_detail(detail);
    });
    let weak = ui.as_weak();
    ui.on_report_submitted(move |title, description| {
        let Some(ui) = weak.upgrade() else { return };
        let (status, detail) = open_issue(&format!("Companion: {title}"), &description, "bug");
        ui.set_report_status(status);
        ui.set_report_detail(detail);
    });
}
