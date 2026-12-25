//! The state behind the page tabs, the split view and the workspace strip of one window: the workspaces, the page area's
//! size, the drags in progress and the saver. Plain Rust, so every rule is tested here. The window side (the Slint models
//! and callbacks) is written by [`crate::shell_glue!`], which wraps a [`Desk`] in each app.

use std::cell::{Cell, Ref, RefCell, RefMut};

use crate::Routes;
use crate::tabs::{PageTabs, StripMenu, TabMenuRow, action, reopen_shortcut};
use crate::tile_drop::{self, Hit, Plan, Zone};
use crate::tiles::{Edge, GROUP_CAP, GroupId, GroupRect, HandleRect, Orientation, TileLayout};
use crate::workspace::{Saver, Workspaces};

/// The thickness of the bar between two tile groups, in pixels.
pub const TILE_HANDLE: f32 = 6.0;

/// How long after the last change the workspaces are saved.
pub const SAVE_DELAY: std::time::Duration = std::time::Duration::from_secs(1);

/// What a tile group's header shows for its page. The app reads it from the page's route.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageHeader {
    /// The name of the page's icon.
    pub icon: String,
    pub title: String,
    pub crumbs: Vec<String>,
    /// The page has a link to share.
    pub can_share: bool,
    /// The page has an inspector pane.
    pub inspector: bool,
}

/// One tile group as the window draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct TileView {
    pub rect: GroupRect,
    pub focused: bool,
    /// The titles of the group's page tabs.
    pub titles: Vec<String>,
    pub active: usize,
    pub pinned: usize,
    /// The route of the active tab, or empty when the group has no tab.
    pub route: String,
}

/// The preview of a page tab drag: the group under the pointer with its drop zone, and the ghost at the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct DragView {
    /// The group under the pointer, or -1.
    pub group: i32,
    /// The zone code of `TileGroup.drop-zone`: 0 none, 1 left, 2 right, 3 top, 4 bottom, 5 centre.
    pub zone: i32,
    /// The insertion mark in that group's strip, or -1.
    pub mark: i32,
    /// A drop here is refused.
    pub refused: bool,
    /// The dragged tab's label, or `None` when no drag is running.
    pub label: Option<String>,
    pub x: f32,
    pub y: f32,
    /// The ghost shows the refused look.
    pub ghost_refused: bool,
}

/// What a menu pick did, for the window to act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// Nothing changed.
    Nothing,
    /// The focused page may be another one: show it.
    Page,
    /// Only the strips changed: draw them again.
    Strips,
    /// Copy the link of this route.
    CopyLink(String),
    /// Open this route in a new tab.
    Open(String),
    /// Ask for the workspace's new name, starting from this one.
    Rename(String),
}

impl Picked {
    fn page_if(changed: bool) -> Self {
        if changed { Self::Page } else { Self::Nothing }
    }
}

/// A page tab drag in progress: the dragged tab, its label, the pointer in page area pixels, and what a drop there would do.
struct TileDrag {
    source: GroupId,
    index: usize,
    label: String,
    x: f32,
    y: f32,
    hit: Option<Hit>,
    plan: Plan,
}

/// The drop overlay while a drag is over a group: `(zone, strip mark, refused)`, with the codes of [`DragView::zone`].
fn drop_view(zone: Zone, plan: &Plan) -> (i32, i32, bool) {
    let refused = *plan == Plan::Refused;
    match (zone, plan) {
        (_, Plan::Nothing) => (0, -1, false),
        (Zone::Edge(Edge::Left), _) => (1, -1, refused),
        (Zone::Edge(Edge::Right), _) => (2, -1, refused),
        (Zone::Edge(Edge::Top), _) => (3, -1, refused),
        (Zone::Edge(Edge::Bottom), _) => (4, -1, refused),
        (Zone::Centre, _) => (5, -1, refused),
        (
            Zone::Strip(_),
            Plan::Move {
                mark: Some(mark), ..
            },
        ) => (0, *mark as i32, false),
        (Zone::Strip(_), _) => (0, -1, false),
    }
}

/// The page overflow menu's rows: the page in a new tab, and the tab twice.
pub fn page_menu_rows() -> Vec<TabMenuRow> {
    vec![
        action("open_new_tab", "Open in new tab", true),
        action("duplicate", "Duplicate tab", true),
    ]
}

/// The tabs, the groups and the workspaces of one window. Methods that change something say so in their result; the caller
/// then draws the window again.
pub struct Desk<R: Routes> {
    workspaces: RefCell<Workspaces<R>>,
    /// The bars of the last layout, in the order the window draws them: a drag finds its split from the path.
    handles: RefCell<Vec<HandleRect>>,
    /// The page area's size in pixels, from the window. Zero until the window reports it.
    area: Cell<(f32, f32)>,
    drag: RefCell<Option<TileDrag>>,
    /// The workspace tab dragged in the strip, if any, and the insertion mark of that drag (`-1` for none).
    workspace_drag: Cell<Option<usize>>,
    workspace_mark: Cell<i32>,
    saver: Saver,
}

impl<R: Routes> Desk<R> {
    /// The state for `workspaces`, saved through `saver`.
    pub fn new(workspaces: Workspaces<R>, saver: Saver) -> Self {
        Self {
            workspaces: RefCell::new(workspaces),
            handles: RefCell::default(),
            area: Cell::new((0.0, 0.0)),
            drag: RefCell::default(),
            workspace_drag: Cell::new(None),
            workspace_mark: Cell::new(-1),
            saver,
        }
    }

    pub fn workspaces(&self) -> Ref<'_, Workspaces<R>> {
        self.workspaces.borrow()
    }

    pub fn workspaces_mut(&self) -> RefMut<'_, Workspaces<R>> {
        self.workspaces.borrow_mut()
    }

    /// Saves the workspaces now, when they changed since the last save. A failed write is reported on stderr, and the app keeps
    /// running.
    pub fn save(&self) {
        if let Err(error) = self.saver.save(&self.workspaces.borrow()) {
            eprintln!("rimelight: the workspaces were not saved: {error}");
        }
    }

    // The page tabs of the focused group.

    /// Runs `f` on the focused group's page tabs. `None` when no workspace is open.
    pub fn view<T>(&self, f: impl FnOnce(&PageTabs<R>) -> T) -> Option<T> {
        self.workspaces.borrow().active_pages().map(f)
    }

    /// Runs `f` on the focused group's page tabs, for changing, then keeps the workspace in shape. `None` when no workspace is
    /// open.
    pub fn edit<T>(&self, f: impl FnOnce(&mut PageTabs<R>) -> T) -> Option<T> {
        let mut workspaces = self.workspaces.borrow_mut();
        let result = workspaces.active_pages_mut().map(f);
        workspaces.tidy_active();
        result
    }

    /// Opens a blank workspace when none is open, so that a page can open.
    pub fn ensure_workspace(&self) {
        let mut workspaces = self.workspaces.borrow_mut();
        if workspaces.is_empty() {
            workspaces.new_blank_workspace();
        }
    }

    /// The index of the focused tab (0 when no tab is open).
    pub fn active(&self) -> usize {
        self.view(|pages| pages.active).unwrap_or(0)
    }

    /// The route of tab `index`, if it is open.
    pub fn route(&self, index: usize) -> Option<String> {
        self.view(|pages| pages.route(index)).flatten()
    }

    /// The route of the focused tab, or `None` when no page is open.
    pub fn active_route(&self) -> Option<String> {
        self.view(PageTabs::active_route).flatten()
    }

    /// The focused tab has a step back in its history.
    pub fn can_back(&self) -> bool {
        self.view(PageTabs::can_back).unwrap_or(false)
    }

    /// The focused tab has a step forward in its history.
    pub fn can_forward(&self) -> bool {
        self.view(PageTabs::can_forward).unwrap_or(false)
    }

    /// Activates the tab showing `route`, opening it first when it is not open.
    pub fn open(&self, route: &str, title: &str) {
        self.ensure_workspace();
        self.edit(|pages| pages.open(route, title));
    }

    /// Replaces the focused tab's route and pushes it onto that tab's history.
    pub fn navigate(&self, route: &str, title: &str) {
        self.ensure_workspace();
        self.edit(|pages| pages.navigate(route, title));
    }

    /// Opens `route` in a new tab, which becomes the focused one.
    pub fn open_new_tab(&self, route: &str, title: &str) {
        self.ensure_workspace();
        self.edit(|pages| pages.open_new_tab(route, title));
    }

    /// Moves the focused tab back one step. False when there is nothing to go back to.
    pub fn back(&self) -> bool {
        self.edit(PageTabs::back).flatten().is_some()
    }

    /// Moves the focused tab forward one step. False when there is nothing to go to.
    pub fn forward(&self) -> bool {
        self.edit(PageTabs::forward).flatten().is_some()
    }

    /// Makes tab `index` the focused one. False when there is no such tab.
    pub fn select(&self, index: usize) -> bool {
        self.edit(|pages| pages.select(index)).unwrap_or(false)
    }

    /// Closes tab `index`. False when there is no such tab.
    pub fn close(&self, index: usize) -> bool {
        self.edit(|pages| pages.close(index)).unwrap_or(false)
    }

    /// Reopens the last closed tab. False when there is none.
    pub fn reopen_tab(&self) -> bool {
        self.edit(PageTabs::reopen).flatten().is_some()
    }

    /// The page tab menu's rows for tab `index` of the focused group. The split rows need two tabs and a layout below its cap;
    /// a phone has none, since it keeps one group.
    pub fn tab_menu_rows(&self, phone: bool, index: usize) -> Vec<TabMenuRow> {
        let workspaces = self.workspaces.borrow();
        let Some(pages) = workspaces.active_pages() else {
            return Vec::new();
        };
        let groups = workspaces.active_tiles().map_or(0, TileLayout::group_count);
        let split = (!phone).then_some(groups < GROUP_CAP && pages.pages.len() >= 2);
        pages.tab_menu_rows(index, split)
    }

    /// Runs the page tab menu's pick `id` on tab `index`.
    pub fn pick_tab_menu(&self, index: usize, id: &str) -> Picked {
        match id {
            "copy_link" => self.route(index).map_or(Picked::Nothing, Picked::CopyLink),
            "close" => Picked::page_if(self.close(index)),
            "close_others" => self.bulk_close(|pages| {
                pages.close_others(index);
            }),
            "close_left" => self.bulk_close(|pages| {
                pages.close_left(index);
            }),
            "close_right" => self.bulk_close(|pages| {
                pages.close_right(index);
            }),
            "close_all" => self.bulk_close(PageTabs::close_all),
            "duplicate" => Picked::page_if(self.edit(|pages| pages.duplicate(index)) == Some(true)),
            "split_right" => Picked::page_if(self.split(index, Edge::Right)),
            "split_down" => Picked::page_if(self.split(index, Edge::Bottom)),
            "pin" => {
                self.edit(|pages| {
                    let pinned = pages.pages.get(index).is_some_and(|tab| tab.pinned);
                    pages.set_pinned(index, !pinned)
                });
                Picked::Strips
            }
            "reopen" => Picked::page_if(self.reopen_tab()),
            _ => Picked::Nothing,
        }
    }

    fn bulk_close(&self, close: impl FnOnce(&mut PageTabs<R>)) -> Picked {
        self.edit(close);
        Picked::Page
    }

    /// Runs the page overflow menu's pick `id` on the focused tab.
    pub fn pick_page_menu(&self, id: &str) -> Picked {
        match id {
            "open_new_tab" => self.active_route().map_or(Picked::Nothing, Picked::Open),
            "duplicate" => self.pick_tab_menu(self.active(), "duplicate"),
            _ => Picked::Nothing,
        }
    }

    // The tile groups.

    /// Records the page area's size, from the window.
    pub fn set_area(&self, width: f32, height: f32) {
        self.area.set((width, height));
    }

    /// The group that has the focus, or `None` when no workspace is open.
    pub fn focused_group(&self) -> Option<GroupId> {
        self.workspaces
            .borrow()
            .active_tiles()
            .map(TileLayout::focused_group)
    }

    /// Focuses tile group `id`. False when there is no such group.
    pub fn focus(&self, id: GroupId) -> bool {
        self.workspaces
            .borrow_mut()
            .active_tiles_mut()
            .is_some_and(|tiles| tiles.focus(id))
    }

    /// Splits the focused group on `edge`, moving tab `index` of it into the new group. False when the split is refused.
    pub fn split(&self, index: usize, edge: Edge) -> bool {
        let mut workspaces = self.workspaces.borrow_mut();
        let done = workspaces.active_tiles_mut().is_some_and(|tiles| {
            let group = tiles.focused_group();
            tiles.split(group, edge, Some((group, index))).is_ok()
        });
        workspaces.tidy_active();
        done
    }

    /// Lays the active workspace's groups out in the page area: the groups and the bars between them. A phone shows the focused
    /// group alone, with no bars. The bars are kept for [`Desk::drag_handle`].
    pub fn layout(&self, phone: bool) -> (Vec<TileView>, Vec<HandleRect>) {
        let workspaces = self.workspaces.borrow();
        let (width, height) = self.area.get();
        let (views, bars) = workspaces
            .active_tiles()
            .map_or_else(Default::default, |tiles| {
                let focused = tiles.focused_group();
                let (rects, bars) = if phone {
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
                let views = rects
                    .into_iter()
                    .filter_map(|rect| {
                        let pages = tiles.group(rect.id)?.tabs();
                        Some(TileView {
                            focused: rect.id == focused,
                            rect,
                            titles: pages.pages.iter().map(|tab| tab.title.clone()).collect(),
                            active: pages.active,
                            pinned: pages.pinned_count(),
                            route: pages.active_route().unwrap_or_default(),
                        })
                    })
                    .collect();
                (views, bars)
            });
        self.handles.borrow_mut().clone_from(&bars);
        (views, bars)
    }

    /// Moves the split behind bar `index` of the last layout so that the bar sits at the pointer. False when there is no such bar.
    pub fn drag_handle(&self, index: usize, x: f32, y: f32) -> bool {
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

    // A page tab dragged between the groups.

    fn drop_plan(&self, source: GroupId, index: usize, x: f32, y: f32) -> (Option<Hit>, Plan) {
        let workspaces = self.workspaces.borrow();
        let Some(tiles) = workspaces.active_tiles() else {
            return (None, Plan::Nothing);
        };
        let (width, height) = self.area.get();
        let groups = tile_drop::drop_groups(tiles, width, height, TILE_HANDLE);
        let hit = tile_drop::hit_test(&groups, x, y);
        (hit, tile_drop::plan(tiles, source, index, hit))
    }

    /// Tab `index` of group `source` was dragged to page area point (`x`, `y`). The first move starts the drag. False when there
    /// is no such tab.
    pub fn tile_drag_moved(&self, source: GroupId, index: usize, x: f32, y: f32) -> bool {
        let title = self.workspaces.borrow().active_tiles().and_then(|tiles| {
            let page = tiles.group(source)?.tabs().pages.get(index)?;
            Some(page.title.clone())
        });
        let Some(title) = title else {
            return false;
        };
        let (hit, plan) = self.drop_plan(source, index, x, y);
        let mut drag = self.drag.borrow_mut();
        let label = drag.take().map_or(title, |running| running.label);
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

    /// The drag ends at page area point (`x`, `y`): a split, or a move into a group. An emptied source group closes. Returns
    /// whether a tab moved.
    pub fn tile_drag_dropped(&self, x: f32, y: f32) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        let (_, plan) = self.drop_plan(drag.source, drag.index, x, y);
        let mut workspaces = self.workspaces.borrow_mut();
        let done = workspaces
            .active_tiles_mut()
            .is_some_and(|tiles| match plan {
                Plan::Split { group, edge } => tiles
                    .split(group, edge, Some((drag.source, drag.index)))
                    .is_ok(),
                Plan::Move { group, to, .. } => {
                    tiles.move_tab(drag.source, drag.index, group, to).is_ok()
                }
                Plan::Nothing | Plan::Refused => false,
            });
        workspaces.tidy_active();
        done
    }

    /// Ends the drag without a drop. Returns whether one was running.
    pub fn tile_drag_cancelled(&self) -> bool {
        self.drag.take().is_some()
    }

    /// The preview of the drag in progress.
    pub fn drag_view(&self) -> DragView {
        let drag = self.drag.borrow();
        let mut view = DragView {
            group: -1,
            zone: 0,
            mark: -1,
            refused: false,
            label: None,
            x: 0.0,
            y: 0.0,
            ghost_refused: false,
        };
        let Some(drag) = drag.as_ref() else {
            return view;
        };
        if let Some(hit) = drag.hit {
            view.group = hit.group.0 as i32;
            (view.zone, view.mark, view.refused) = drop_view(hit.zone, &drag.plan);
        }
        view.label = Some(drag.label.clone());
        (view.x, view.y) = (drag.x, drag.y);
        view.ghost_refused = drag.plan == Plan::Refused;
        view
    }

    // The workspaces.

    /// The route of the active page of workspace `index`, if there is one.
    pub fn workspace_route(&self, index: usize) -> Option<String> {
        self.workspaces
            .borrow()
            .get(index)
            .and_then(|workspace| workspace.active_route())
    }

    /// The workspace menu's rows for workspace `index`. `compact` is the phone sheet's shorter menu.
    pub fn workspace_menu_rows(&self, index: usize, compact: bool) -> Vec<TabMenuRow> {
        let workspaces = self.workspaces.borrow();
        StripMenu {
            noun: "workspace",
            pinned: &workspaces.pinned_flags(),
            index,
            reopen_shortcut: reopen_shortcut("W"),
            reopen_enabled: workspaces.closed_len() > 0,
            rename: true,
            split: None,
            compact,
        }
        .rows()
    }

    /// Runs the workspace menu's pick `id` on workspace `index`.
    pub fn pick_workspace_menu(&self, index: usize, id: &str) -> Picked {
        let mut workspaces = self.workspaces.borrow_mut();
        let changed = match id {
            "copy_link" => {
                drop(workspaces);
                return self
                    .workspace_route(index)
                    .map_or(Picked::Nothing, Picked::CopyLink);
            }
            "rename" => {
                let name = workspaces.get(index).and_then(|tab| tab.name());
                return Picked::Rename(name.unwrap_or_default().to_owned());
            }
            "close" => workspaces.close(index),
            "close_others" => workspaces.close_others(index),
            "close_left" => workspaces.close_left(index),
            "close_right" => workspaces.close_right(index),
            "close_all" => {
                workspaces.close_all();
                true
            }
            "duplicate" => workspaces.duplicate(index),
            "pin" => {
                let pinned = workspaces.get(index).is_some_and(|tab| tab.pinned());
                workspaces.set_pinned(index, !pinned)
            }
            "reopen" => workspaces.reopen().is_some(),
            _ => return Picked::Nothing,
        };
        if changed {
            Picked::Page
        } else {
            Picked::Strips
        }
    }

    /// Renames workspace `index`. An empty name makes it automatic again.
    pub fn rename_workspace(&self, index: usize, name: &str) -> bool {
        self.workspaces
            .borrow_mut()
            .rename(index, Some(name.to_owned()))
    }

    /// Workspace tab `index` was dragged to strip point `x`. False when there is no such workspace.
    pub fn workspace_drag_moved(&self, index: usize, x: f32) -> bool {
        let pinned = self.workspaces.borrow().pinned_flags();
        let slot = tile_drop::insertion_slot(&pinned, x);
        let Some((_, mark)) = tile_drop::reorder(&pinned, index, slot) else {
            return false;
        };
        self.workspace_drag.set(Some(index));
        self.workspace_mark.set(mark.map_or(-1, |at| at as i32));
        true
    }

    /// Drops the dragged workspace tab at strip point `x`. Returns whether the order changed.
    pub fn workspace_drag_dropped(&self, x: f32) -> bool {
        self.workspace_mark.set(-1);
        let Some(from) = self.workspace_drag.take() else {
            return false;
        };
        let mut workspaces = self.workspaces.borrow_mut();
        let pinned = workspaces.pinned_flags();
        let slot = tile_drop::insertion_slot(&pinned, x);
        match tile_drop::reorder(&pinned, from, slot) {
            Some((to, Some(_))) => workspaces.move_workspace(from, to),
            _ => false,
        }
    }

    /// The insertion mark of the workspace drag (`-1` for none).
    pub fn workspace_mark(&self) -> i32 {
        self.workspace_mark.get()
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::routes::test_routes::TestRoutes;
    use crate::workspace::MemoryStore;

    /// A window of 1000 by 600 with three tabs in one group: Dashboard, Tasks and Notes (focused).
    fn desk() -> Desk<TestRoutes> {
        let store = Rc::new(MemoryStore::default());
        let desk = Desk::new(Workspaces::default(), Saver::new(store, None));
        desk.set_area(1000.0, 600.0);
        for (route, title) in [
            ("/home", "Dashboard"),
            ("/home/todos", "Tasks"),
            ("/home/notes", "Notes"),
        ] {
            desk.open_new_tab(route, title);
        }
        desk
    }

    fn titles(desk: &Desk<TestRoutes>) -> Vec<Vec<String>> {
        desk.layout(false)
            .0
            .into_iter()
            .map(|view| view.titles)
            .collect()
    }

    #[test]
    fn a_split_makes_two_groups_and_a_bar_that_moves() {
        let desk = desk();
        assert_eq!(desk.pick_tab_menu(1, "split_right"), Picked::Page);
        assert_eq!(titles(&desk), [vec!["Dashboard", "Notes"], vec!["Tasks"]]);
        let (views, bars) = desk.layout(false);
        assert_eq!((views.len(), bars.len()), (2, 1));
        assert!(desk.drag_handle(0, 250.0, 0.0));
        assert!((desk.layout(false).1[0].x - 247.0).abs() < 1.0);
        assert!(!desk.drag_handle(1, 250.0, 0.0));
    }

    #[test]
    fn a_phone_shows_the_focused_group_alone() {
        let desk = desk();
        desk.pick_tab_menu(1, "split_right");
        let (views, bars) = desk.layout(true);
        assert_eq!(views.len(), 1);
        assert_eq!(Some(views[0].rect.id), desk.focused_group());
        assert!((views[0].rect.w - 1000.0).abs() < f32::EPSILON);
        assert!(bars.is_empty());
        let split_rows = |phone| {
            desk.tab_menu_rows(phone, 0)
                .iter()
                .filter(|row| row.id.starts_with("split_"))
                .count()
        };
        assert_eq!(split_rows(true), 0);
    }

    #[test]
    fn a_tab_dragged_to_the_edge_previews_and_then_splits() {
        let desk = desk();
        let group = desk.focused_group().expect("a group");
        assert_eq!(desk.drag_view().label, None);
        assert!(desk.tile_drag_moved(group, 0, 990.0, 300.0));
        let view = desk.drag_view();
        assert_eq!((view.group, view.zone, view.mark), (group.0 as i32, 2, -1));
        assert_eq!(view.label.as_deref(), Some("Dashboard"));
        assert!(!view.refused && !view.ghost_refused);
        assert!(desk.tile_drag_dropped(990.0, 300.0));
        assert_eq!(desk.drag_view().label, None);
        assert_eq!(titles(&desk).len(), 2);
    }

    #[test]
    fn a_cancelled_drag_changes_nothing() {
        let desk = desk();
        let group = desk.focused_group().expect("a group");
        assert!(desk.tile_drag_moved(group, 0, 990.0, 300.0));
        assert!(desk.tile_drag_cancelled());
        assert!(!desk.tile_drag_cancelled());
        assert!(!desk.tile_drag_dropped(990.0, 300.0));
        assert_eq!(titles(&desk).len(), 1);
        assert!(!desk.tile_drag_moved(group, 9, 990.0, 300.0));
    }

    #[test]
    fn a_tab_menu_acts_on_its_own_tab() {
        let desk = desk();
        assert_eq!(
            desk.pick_tab_menu(1, "copy_link"),
            Picked::CopyLink("/home/todos".to_owned())
        );
        assert_eq!(desk.pick_tab_menu(0, "pin"), Picked::Strips);
        assert_eq!(desk.layout(false).0[0].pinned, 1);
        assert_eq!(desk.pick_tab_menu(1, "close"), Picked::Page);
        assert_eq!(titles(&desk), [vec!["Dashboard", "Notes"]]);
        assert_eq!(desk.pick_tab_menu(0, "reopen"), Picked::Page);
        assert_eq!(desk.active_route().as_deref(), Some("/home/todos"));
        assert_eq!(desk.pick_tab_menu(7, "close"), Picked::Nothing);
        assert_eq!(desk.pick_tab_menu(0, "unknown"), Picked::Nothing);
    }

    #[test]
    fn the_page_menu_acts_on_the_focused_tab() {
        let desk = desk();
        assert_eq!(
            desk.pick_page_menu("open_new_tab"),
            Picked::Open("/home/notes".to_owned())
        );
        assert_eq!(desk.pick_page_menu("duplicate"), Picked::Page);
        assert_eq!(titles(&desk)[0].len(), 4);
    }

    #[test]
    fn a_workspace_menu_renames_copies_and_closes() {
        let desk = desk();
        assert_eq!(
            desk.pick_workspace_menu(0, "rename"),
            Picked::Rename(String::new())
        );
        assert!(desk.rename_workspace(0, "Work"));
        assert_eq!(
            desk.pick_workspace_menu(0, "rename"),
            Picked::Rename("Work".to_owned())
        );
        assert_eq!(
            desk.pick_workspace_menu(0, "copy_link"),
            Picked::CopyLink("/home/notes".to_owned())
        );
        assert_eq!(desk.pick_workspace_menu(0, "close"), Picked::Page);
        assert_eq!(desk.active_route(), None);
        assert_eq!(desk.pick_workspace_menu(0, "close"), Picked::Strips);
        assert_eq!(desk.pick_workspace_menu(0, "reopen"), Picked::Page);
        assert_eq!(desk.active_route().as_deref(), Some("/home/notes"));
    }

    #[test]
    fn history_steps_in_the_focused_tab() {
        let desk = desk();
        assert!(!desk.can_back() && !desk.back());
        desk.navigate("/home/time", "Timesheet");
        assert!(desk.back());
        assert_eq!(desk.active_route().as_deref(), Some("/home/notes"));
        assert!(desk.can_forward() && desk.forward());
        assert_eq!(desk.active_route().as_deref(), Some("/home/time"));
    }
}
