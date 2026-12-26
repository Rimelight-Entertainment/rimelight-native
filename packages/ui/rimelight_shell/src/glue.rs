//! The window side of the shell. Slint generates the markup's types again in every app, so this part is a macro that each app
//! expands over its own types.

/// Answers one callback of a global through a weak hold on `owner`: the body runs while the owner is alive. A part of
/// [`shell_glue!`](crate::shell_glue!).
#[doc(hidden)]
#[macro_export]
macro_rules! shell_on {
    ($global:expr, $owner:expr, $callback:ident, |$host:ident $(, $arg:pat_param)*| $body:expr) => {{
        let weak = ::std::rc::Rc::downgrade($owner);
        $global.$callback(move |$($arg),*| {
            if let Some($host) = weak.upgrade() {
                $body
            }
        });
    }};
}

/// Writes the module `shell_glue`: what every app on `ShellWindow` does the same way with the shell's globals.
///
/// - `Tabs`: a [`Desk`](crate::desk::Desk) bound to the window's tab, group and workspace models. It saves a second after the
///   last change.
/// - `TabHost`: what the app does when the page changes. The tab, group and workspace actions come with the trait.
/// - `wire_tabs`: answers the tab, split view, workspace, Share and page menu callbacks of `Shell`.
/// - `wire_window_keys`: runs the window's shortcuts from the running keymap.
/// - `Toasts`: the toast stack, with the toasts announced elsewhere.
/// - `start_clock`: the status bar's clock.
///
/// ```ignore
/// use crate::routes::MyRoutes;
/// rimelight_shell::shell_glue!(crate::generated, MyRoutes);
/// use shell_glue::{TabHost, Tabs, Toasts, start_clock, wire_tabs, wire_window_keys};
/// ```
///
/// The first argument is the module with the Slint types, the second the app's [`Routes`](crate::Routes), in scope where the
/// macro is called. The app needs `slint`, `chrono`, `rimelight_keymap` and `rimelight_ui_kit` as dependencies.
#[macro_export]
macro_rules! shell_glue {
    ($($ui:ident)::+, $routes:ident) => {
        pub(crate) mod shell_glue {
            use ::std::cell::{OnceCell, RefCell};
            use ::std::collections::HashMap;
            use ::std::ops::Deref;
            use ::std::rc::{Rc, Weak as RcWeak};
            use ::std::time::Duration;

            use ::rimelight_keymap::{Platform, press_chord};
            use ::rimelight_ui_kit::toast::{
                Record, Toast, ToastQueue, Tone, sync_model, take_announced,
            };
            use ::slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, Timer, TimerMode, VecModel};
            use $crate::desk::{Desk, PageHeader, Picked, SAVE_DELAY, page_menu_rows};
            use $crate::tabs::TabMenuRow;
            use $crate::tiles::{GroupId, Orientation};
            use $crate::workspace::{Saver, Workspaces};

            use super::$routes as AppRoutes;
            use $($ui)::+::{
                AppWindow, BreadcrumbItem, CheckState, MenuItem, MenuItemKind, Shell, TabStripItem, TileGroup, TileHandle,
                ToastItem, UiPalette, WindowCtl,
            };

            /// A tab of a strip. A pinned tab draws the first letter of its title, in capitals.
            fn strip_item(title: &str) -> TabStripItem {
                let letter = title.chars().next();
                TabStripItem {
                    label: title.into(),
                    short_label: letter
                        .map(|c| c.to_uppercase().collect::<String>())
                        .unwrap_or_default()
                        .into(),
                }
            }

            /// Puts `rows` into a model. A model of the same length is updated row by row, so the elements that draw its rows stay
            /// alive and keep the grab of a drag in progress. A different length resets the model.
            fn replace_rows<T: Clone + 'static>(model: &VecModel<T>, rows: Vec<T>) {
                if model.row_count() == rows.len() {
                    for (at, row) in rows.into_iter().enumerate() {
                        model.set_row_data(at, row);
                    }
                } else {
                    model.set_vec(rows);
                }
            }

            /// Menu rows as the window shows them.
            pub(crate) fn menu_items(rows: &[TabMenuRow]) -> ModelRc<MenuItem> {
                let items = rows.iter().map(|row| MenuItem {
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
                });
                ModelRc::new(items.collect::<VecModel<_>>())
            }

            type Models<T> = RefCell<HashMap<i32, Rc<VecModel<T>>>>;

            /// The model of group `id`: the same one for the life of the group, so a new layout only replaces its rows. A fresh
            /// model would rebuild the strip's tabs on the first move of a drag, and the drag would end there.
            fn group_model<T: Clone + 'static>(models: &Models<T>, id: i32) -> Rc<VecModel<T>> {
                models.borrow_mut().entry(id).or_default().clone()
            }

            /// The window's tabs, groups and workspaces, bound to its models. Every change ends in [`Tabs::sync`].
            pub(crate) struct Tabs {
                desk: Desk<AppRoutes>,
                window: ::slint::Weak<AppWindow>,
                /// The header of the page at a route.
                header: fn(&str) -> PageHeader,
                /// The focused group's strip (`open-tabs`).
                open: Rc<VecModel<TabStripItem>>,
                workspace_tabs: Rc<VecModel<TabStripItem>>,
                groups: Rc<VecModel<TileGroup>>,
                handles: Rc<VecModel<TileHandle>>,
                group_tabs: Models<TabStripItem>,
                group_crumbs: Models<BreadcrumbItem>,
                /// Restarted by each change, so the save runs [`SAVE_DELAY`] after the last one.
                save_timer: Timer,
                /// This value, for the timer: the timer must not keep it alive.
                me: RcWeak<Tabs>,
            }

            impl Deref for Tabs {
                type Target = Desk<AppRoutes>;

                fn deref(&self) -> &Self::Target {
                    &self.desk
                }
            }

            impl Tabs {
                pub(crate) fn new(
                    ui: &AppWindow,
                    workspaces: Workspaces<AppRoutes>,
                    saver: Saver,
                    header: fn(&str) -> PageHeader,
                ) -> Rc<Self> {
                    let tabs = Rc::new_cyclic(|me| Self {
                        desk: Desk::new(workspaces, saver),
                        window: ui.as_weak(),
                        header,
                        open: Rc::default(),
                        workspace_tabs: Rc::default(),
                        groups: Rc::default(),
                        handles: Rc::default(),
                        group_tabs: RefCell::default(),
                        group_crumbs: RefCell::default(),
                        save_timer: Timer::default(),
                        me: me.clone(),
                    });
                    let shell = ui.global::<Shell>();
                    shell.set_open_tabs(tabs.open.clone().into());
                    shell.set_workspace_tabs(tabs.workspace_tabs.clone().into());
                    shell.set_tile_groups(tabs.groups.clone().into());
                    shell.set_tile_handles(tabs.handles.clone().into());
                    shell.set_page_menu_items(menu_items(&page_menu_rows()));
                    tabs
                }

                fn schedule_save(&self) {
                    let me = self.me.clone();
                    self.save_timer.start(TimerMode::SingleShot, SAVE_DELAY, move || {
                        if let Some(tabs) = me.upgrade() {
                            tabs.save();
                        }
                    });
                }

                /// Saves now in place of the pending save. Called on exit.
                pub(crate) fn flush(&self) {
                    self.save_timer.stop();
                    self.save();
                }

                /// Reads the tab titles from the routes again, and draws them.
                pub(crate) fn retitle(&self) {
                    self.workspaces_mut().refresh_titles();
                    self.sync();
                }

                /// Draws the active workspace's groups, the strips and the back and forward buttons. Every change ends here, so it
                /// also starts the save.
                pub(crate) fn sync(&self) {
                    let Some(ui) = self.window.upgrade() else {
                        return;
                    };
                    self.schedule_save();
                    let shell = ui.global::<Shell>();
                    let (views, bars) = self.layout(shell.get_phone());
                    let mut focused = (Vec::new(), 0, 0);
                    let mut groups = Vec::new();
                    for view in views {
                        let id = view.rect.id.0 as i32;
                        let header = (self.header)(&view.route);
                        let items: Vec<TabStripItem> = view.titles.iter().map(|title| strip_item(title)).collect();
                        let crumbs = header.crumbs.iter().map(|label| BreadcrumbItem {
                            label: label.as_str().into(),
                            ..Default::default()
                        });
                        let crumb_rows = group_model(&self.group_crumbs, id);
                        replace_rows(&crumb_rows, crumbs.collect());
                        let tab_rows = group_model(&self.group_tabs, id);
                        replace_rows(&tab_rows, items.clone());
                        let (active, pinned) = (view.active as i32, view.pinned as i32);
                        if view.focused {
                            focused = (items, active, pinned);
                        }
                        groups.push(TileGroup {
                            id,
                            x: view.rect.x,
                            y: view.rect.y,
                            w: view.rect.w,
                            h: view.rect.h,
                            focused: view.focused,
                            icon: header.icon.into(),
                            tabs: tab_rows.into(),
                            active,
                            pinned_count: pinned,
                            title: header.title.into(),
                            route: view.route.into(),
                            crumbs: crumb_rows.into(),
                            can_share: header.can_share,
                            inspector_available: header.inspector,
                        });
                    }
                    let bars = bars.into_iter().map(|bar| TileHandle {
                        x: bar.x,
                        y: bar.y,
                        w: bar.w,
                        h: bar.h,
                        vertical_bar: bar.orientation == Orientation::Horizontal,
                    });
                    replace_rows(&self.groups, groups);
                    replace_rows(&self.handles, bars.collect());
                    self.sync_drag();
                    let (items, active, pinned) = focused;
                    self.open.set_vec(items);
                    shell.set_open_active(active);
                    shell.set_open_pinned_count(pinned);
                    shell.set_can_back(self.can_back());
                    shell.set_can_forward(self.can_forward());

                    let workspaces = self.workspaces();
                    let names = (0..workspaces.len())
                        .map(|at| strip_item(&workspaces.display_name(at).unwrap_or_default()));
                    replace_rows(&self.workspace_tabs, names.collect());
                    shell.set_workspace_drop_mark(self.workspace_mark());
                    shell.set_workspace_active(workspaces.active().map_or(-1, |at| at as i32));
                    shell.set_workspace_pinned_count(workspaces.pinned_count() as i32);
                    shell.set_workspace_can_add(!workspaces.is_full());
                    shell.set_workspace_can_reopen(workspaces.closed_len() > 0);
                }

                /// Draws the preview of a tab drag. A pointer move during a drag calls only this, never [`Tabs::sync`]: the groups'
                /// model stays untouched, so nothing is rebuilt under the pointer.
                fn sync_drag(&self) {
                    let Some(ui) = self.window.upgrade() else {
                        return;
                    };
                    let shell = ui.global::<Shell>();
                    let drag = self.drag_view();
                    shell.set_drag_group(drag.group);
                    shell.set_drag_zone(drag.zone);
                    shell.set_drag_mark(drag.mark);
                    shell.set_drag_refused(drag.refused);
                    shell.set_tile_ghost_visible(drag.label.is_some());
                    shell.set_tile_ghost_label(drag.label.unwrap_or_default().into());
                    shell.set_tile_ghost_x(drag.x);
                    shell.set_tile_ghost_y(drag.y);
                    shell.set_tile_ghost_refused(drag.ghost_refused);
                }
            }

            /// The app behind the tabs. It shows the pages; the tab, group and workspace actions are the same in every app.
            pub(crate) trait TabHost: 'static {
                fn tabs(&self) -> &Tabs;

                /// Shows the focused tab's page, or the empty state, then calls [`Tabs::sync`].
                fn show_active(&self);

                /// Opens `route` in a new tab and shows it.
                fn open_new_tab(&self, route: &str);

                /// Copies the link of `route` and says so in a toast.
                fn copy_link(&self, route: &str);

                /// Shows the focused tab's page after a step back or forward.
                fn show_step(&self) {
                    self.show_active();
                }

                /// Runs before the workspaces change: the app can keep what it stores in the active one.
                fn leave_workspace(&self) {}

                /// Shows the active workspace after the workspaces changed.
                fn show_workspace(&self) {
                    self.show_active();
                }

                fn back(&self) {
                    if self.tabs().back() {
                        self.show_step();
                    }
                }

                fn forward(&self) {
                    if self.tabs().forward() {
                        self.show_step();
                    }
                }

                /// Focuses group `group`, and shows its page when another group had the focus. False when there is no such group.
                fn focus_group(&self, group: i32) -> bool {
                    let Ok(id) = u32::try_from(group).map(GroupId) else {
                        return false;
                    };
                    let before = self.tabs().focused_group();
                    if !self.tabs().focus(id) {
                        return false;
                    }
                    if before != Some(id) {
                        self.show_active();
                    }
                    true
                }

                /// Runs a change to the workspaces and shows the active one. When nothing changed, only the strips are drawn.
                fn change_workspaces(&self, change: impl FnOnce(&mut Workspaces<AppRoutes>) -> bool) {
                    self.leave_workspace();
                    let changed = change(&mut self.tabs().workspaces_mut());
                    if changed {
                        self.show_workspace();
                    } else {
                        self.tabs().sync();
                    }
                }

                /// Runs a page tab's or a page's menu pick.
                fn picked(&self, picked: Picked) {
                    match picked {
                        Picked::Page => self.show_active(),
                        Picked::Strips => self.tabs().sync(),
                        Picked::CopyLink(route) => self.copy_link(&route),
                        Picked::Open(route) => self.open_new_tab(&route),
                        Picked::Nothing | Picked::Rename(_) => {}
                    }
                }
            }

            /// The place of a row or a tab that a callback names, or `None` for -1 (none).
            fn place(index: i32) -> Option<usize> {
                usize::try_from(index).ok()
            }

            /// Answers the shell's tab, split view, workspace, Share and page menu callbacks. They hold `host` weakly.
            pub(crate) fn wire_tabs<H: TabHost>(ui: &AppWindow, host: &Rc<H>) {
                let shell = ui.global::<Shell>();

                $crate::shell_on!(shell, host, on_back_requested, |host| host.back());
                $crate::shell_on!(shell, host, on_forward_requested, |host| host.forward());

                // The groups: a press focuses one, and its tabs are shown, closed or asked for their menu.
                $crate::shell_on!(shell, host, on_tile_group_focused, |host, group| {
                    host.focus_group(group);
                });
                $crate::shell_on!(shell, host, on_tile_tab_activated, |host, group, index| {
                    if host.focus_group(group) && place(index).is_some_and(|at| host.tabs().select(at)) {
                        host.show_active();
                    }
                });
                $crate::shell_on!(shell, host, on_tile_tab_closed, |host, group, index| {
                    if host.focus_group(group) && place(index).is_some_and(|at| host.tabs().close(at)) {
                        host.show_active();
                    }
                });
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_tile_tab_context_requested, |host, group, index, _, _| {
                    let Some(ui) = weak.upgrade() else { return };
                    let shell = ui.global::<Shell>();
                    let rows = match place(index) {
                        Some(at) if host.focus_group(group) => host.tabs().tab_menu_rows(shell.get_phone(), at),
                        _ => Vec::new(),
                    };
                    shell.set_open_tab_menu(menu_items(&rows));
                });
                $crate::shell_on!(shell, host, on_open_tab_menu_picked, |host, index, id| {
                    if let Some(at) = place(index) {
                        host.picked(host.tabs().pick_tab_menu(at, &id));
                    }
                });
                $crate::shell_on!(shell, host, on_reopen_tab_requested, |host| {
                    if host.tabs().reopen_tab() {
                        host.show_active();
                    }
                });
                $crate::shell_on!(shell, host, on_page_menu_picked, |host, id| host.picked(host.tabs().pick_page_menu(&id)));
                $crate::shell_on!(shell, host, on_share_menu_picked, |host, id| {
                    if id == "copy_link"
                        && let Some(route) = host.tabs().active_route()
                    {
                        host.copy_link(&route);
                    }
                });

                // The page area's size, and the bars between the groups.
                $crate::shell_on!(shell, host, on_tile_area_resized, |host, width, height| {
                    host.tabs().set_area(width, height);
                    host.tabs().sync();
                });
                $crate::shell_on!(shell, host, on_tile_handle_dragged, |host, index, x, y| {
                    if place(index).is_some_and(|at| host.tabs().drag_handle(at, x, y)) {
                        host.tabs().sync();
                    }
                });

                // A page tab dragged over the page area. A phone has one group and no drag.
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_tile_drag_moved, |host, group, index, x, y| {
                    let phone = weak.upgrade().is_none_or(|ui| ui.global::<Shell>().get_phone());
                    if !phone
                        && let (Ok(group), Some(at)) = (u32::try_from(group), place(index))
                        && host.tabs().tile_drag_moved(GroupId(group), at, x, y)
                    {
                        host.tabs().sync_drag();
                    }
                });
                $crate::shell_on!(shell, host, on_tile_drag_dropped, |host, _, _, x, y| {
                    if host.tabs().tile_drag_dropped(x, y) {
                        host.show_active();
                    } else {
                        host.tabs().sync();
                    }
                });
                $crate::shell_on!(shell, host, on_tile_drag_escaped, |host| {
                    if host.tabs().tile_drag_cancelled() {
                        host.tabs().sync();
                    }
                });

                // The workspace strip and its shortcuts. The digit of a switch arrives as text, from 1.
                $crate::shell_on!(shell, host, on_new_workspace_requested, |host| {
                    host.change_workspaces(|all| all.new_workspace().is_some());
                });
                $crate::shell_on!(shell, host, on_workspace_activated, |host, index| {
                    if let Some(at) = place(index) {
                        host.change_workspaces(|all| all.activate(at));
                    }
                });
                $crate::shell_on!(shell, host, on_switch_workspace_requested, |host, digit| {
                    if let Some(at) = digit.parse::<usize>().ok().and_then(|number| number.checked_sub(1)) {
                        host.change_workspaces(|all| all.activate(at));
                    }
                });
                $crate::shell_on!(shell, host, on_workspace_closed, |host, index| {
                    if let Some(at) = place(index) {
                        host.change_workspaces(|all| all.close(at));
                    }
                });
                $crate::shell_on!(shell, host, on_close_workspace_requested, |host| {
                    let active = host.tabs().workspaces().active();
                    if let Some(at) = active {
                        host.change_workspaces(|all| all.close(at));
                    }
                });
                $crate::shell_on!(shell, host, on_reopen_workspace_requested, |host| {
                    host.change_workspaces(|all| all.reopen().is_some());
                });
                $crate::shell_on!(shell, host, on_workspace_drag_moved, |host, index, x, _| {
                    if place(index).is_some_and(|at| host.tabs().workspace_drag_moved(at, x)) {
                        host.tabs().sync();
                    }
                });
                $crate::shell_on!(shell, host, on_workspace_drag_dropped, |host, _, x, _| {
                    host.tabs().workspace_drag_dropped(x);
                    host.tabs().sync();
                });
                $crate::shell_on!(shell, host, on_workspace_renamed, |host, index, name| {
                    if place(index).is_some_and(|at| host.tabs().rename_workspace(at, &name)) {
                        host.tabs().sync();
                    }
                });

                // The workspace menu, on a right press in the strip and from the phone sheet's rows (the compact one).
                let open_menu = |weak: &::slint::Weak<AppWindow>, tabs: &Tabs, index: i32, compact: bool| {
                    let rows = place(index).map_or_else(Vec::new, |at| tabs.workspace_menu_rows(at, compact));
                    if let Some(ui) = weak.upgrade() {
                        ui.global::<Shell>().set_open_workspace_menu(menu_items(&rows));
                    }
                };
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_workspace_context_requested, |host, index, _, _| {
                    open_menu(&weak, host.tabs(), index, false);
                });
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_workspace_sheet_menu_requested, |host, index, _, _| {
                    open_menu(&weak, host.tabs(), index, true);
                });
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_workspace_menu_picked, |host, index, id| {
                    let Some(at) = place(index) else { return };
                    host.leave_workspace();
                    match host.tabs().pick_workspace_menu(at, &id) {
                        Picked::Page => host.show_workspace(),
                        Picked::Rename(name) => {
                            if let Some(ui) = weak.upgrade() {
                                ui.invoke_open_workspace_rename(index, name.into());
                            }
                        }
                        other => host.picked(other),
                    }
                });
            }

            /// Runs the window's shortcuts: each press is looked up in `scope` of the running keymap, whose ids are the app's name, a
            /// dot, and the action. `writing` says that a form of the app's own is open, so "?" is text. Any other key goes on to the
            /// focused control.
            pub(crate) fn wire_window_keys(ui: &AppWindow, scope: &'static str, writing: fn(&AppWindow) -> bool) {
                let weak = ui.as_weak();
                ui.global::<Shell>().on_window_key(move |text, ctrl, alt, shift, meta| {
                    let Some(ui) = weak.upgrade() else {
                        return false;
                    };
                    // Escape ends a tab drag, and goes on.
                    if text == "\u{1b}" {
                        ui.global::<Shell>().invoke_tile_drag_escaped();
                    }
                    let chord = press_chord(&text, ctrl, alt, shift, meta, Platform::current());
                    let keymap = ::rimelight_keymap::current();
                    keymap
                        .lookup(&[scope], &chord)
                        .and_then(|id| id.split_once('.'))
                        .is_some_and(|(_, action)| run_action(&ui, action, writing))
                });
            }

            /// Runs the shortcut `action`. False when it is not one here, so the key goes on.
            fn run_action(ui: &AppWindow, action: &str, writing: fn(&AppWindow) -> bool) -> bool {
                let shell = ui.global::<Shell>();
                let window = ui.global::<WindowCtl>();
                let digit = action.strip_prefix("switch-workspace-");
                // While the palette is open, these keys are the palette's.
                let blocked = matches!(
                    action,
                    "reopen-tab" | "new-workspace" | "close-workspace" | "reopen-workspace" | "back" | "forward"
                );
                if (blocked || digit.is_some()) && shell.get_palette_open() {
                    return false;
                }
                if let Some(digit) = digit {
                    shell.invoke_switch_workspace_requested(digit.into());
                    return true;
                }
                match action {
                    "command-palette" => {
                        if !shell.get_palette_open() {
                            shell.invoke_palette_requested();
                        }
                    }
                    "show-shortcuts" => {
                        // "?" types into a field, so it is a shortcut only when nothing takes text.
                        if shell.get_input_focused() || shell.get_palette_open() || shell.get_phone() || writing(ui) {
                            return false;
                        }
                        ui.invoke_open_shortcuts();
                    }
                    "quick-action" => {
                        // A phone with a focused field has no quick action button. The key is still taken.
                        if !(shell.get_phone() && shell.get_input_focused()) {
                            shell.set_quick_menu_request(shell.get_quick_menu_request() + 1);
                        }
                    }
                    "zoom-in" => zoom_by(&shell, 10.0),
                    "zoom-out" => zoom_by(&shell, -10.0),
                    "fullscreen" if window.get_custom_frame() => window.invoke_toggle_full_screen(),
                    "pin-on-top" if window.get_custom_frame() => window.set_pinned(!window.get_pinned()),
                    "reopen-tab" => shell.invoke_reopen_tab_requested(),
                    "new-workspace" => shell.invoke_new_workspace_requested(),
                    "close-workspace" => shell.invoke_close_workspace_requested(),
                    "reopen-workspace" => shell.invoke_reopen_workspace_requested(),
                    "back" => shell.invoke_back_requested(),
                    "forward" => shell.invoke_forward_requested(),
                    // Android Back: the topmost overlay closes first, then the app steps back. With neither, the key goes on.
                    "system-back" => return ui.invoke_close_topmost_overlay() || shell.invoke_system_back(),
                    _ => return false,
                }
                true
            }

            /// Steps the interface zoom, within the slider's range.
            fn zoom_by(shell: &Shell<'_>, step: f32) {
                let next = (shell.get_zoom_percent() + step).clamp(50.0, 150.0);
                shell.set_zoom_percent(next);
                shell.set_zoom_applied(next);
                shell.invoke_zoom_changed(next);
            }

            /// The toast stack. The window counts each toast down; this keeps the queue and the window's model in step.
            pub(crate) struct Toasts {
                queue: RefCell<ToastQueue>,
                model: Rc<VecModel<ToastItem>>,
                /// Takes the toasts announced elsewhere (`rimelight_ui_kit::toast::announce_toast`). It stops with this value.
                timer: OnceCell<Timer>,
            }

            impl Toasts {
                /// How often the announced toasts are taken.
                const TICK: Duration = Duration::from_millis(100);

                /// The window's toast stack. Keep it while the window runs.
                pub(crate) fn start(ui: &AppWindow) -> Rc<Self> {
                    let toasts = Rc::new(Self {
                        queue: RefCell::new(ToastQueue::new()),
                        model: Rc::default(),
                        timer: OnceCell::new(),
                    });
                    let shell = ui.global::<Shell>();
                    shell.set_toasts(toasts.model.clone().into());
                    let weak = Rc::downgrade(&toasts);
                    shell.on_toast_action(move |id| {
                        let Some(toasts) = weak.upgrade() else { return };
                        // The action runs once the queue is free, so it can show a toast itself.
                        let action = toasts.queue.borrow_mut().take_action(&id);
                        if let Some(mut action) = action {
                            action();
                        }
                        toasts.sync();
                    });
                    let weak = Rc::downgrade(&toasts);
                    shell.on_toast_exit(move |id| {
                        if let Some(toasts) = weak.upgrade() {
                            toasts.queue.borrow_mut().remove(&id);
                            toasts.sync();
                        }
                    });
                    let weak = Rc::downgrade(&toasts);
                    let timer = Timer::default();
                    timer.start(TimerMode::Repeated, Self::TICK, move || {
                        if let Some(toasts) = weak.upgrade() {
                            take_announced().into_iter().for_each(|toast| toasts.show(toast));
                        }
                    });
                    let _ = toasts.timer.set(timer);
                    toasts
                }

                pub(crate) fn show(&self, toast: Toast) {
                    self.queue.borrow_mut().show(toast);
                    self.sync();
                }

                /// Brings the window's model in line with the queue's visible toasts, newest first.
                fn sync(&self) {
                    let queue = self.queue.borrow();
                    let rows: Vec<ToastItem> = queue.visible().into_iter().map(toast_item).collect();
                    sync_model(&self.model, &rows, |row| row.id.to_string());
                }
            }

            fn toast_item(record: &Record) -> ToastItem {
                let text = |value: &Option<String>| SharedString::from(value.as_deref().unwrap_or_default());
                ToastItem {
                    id: record.id.as_str().into(),
                    color: match record.tone {
                        Tone::Neutral => UiPalette::Neutral,
                        Tone::Success => UiPalette::Success,
                        Tone::Warning => UiPalette::Warning,
                        Tone::Danger => UiPalette::Error,
                        Tone::Info => UiPalette::Info,
                    },
                    duration: record.duration_ms as i32,
                    dismissible: true,
                    title: record.title.as_str().into(),
                    description: record.description.as_str().into(),
                    icon: text(&record.icon),
                    action_label: text(&record.action_label),
                    aria_label: record.close_label.as_str().into(),
                }
            }

            /// Runs the status bar's clock: the local time as HH:MM. It stops when the timer is dropped.
            pub(crate) fn start_clock(ui: &AppWindow) -> Timer {
                let weak = ui.as_weak();
                let tick = move || {
                    if let Some(ui) = weak.upgrade() {
                        let now = ::chrono::Local::now().format("%H:%M").to_string();
                        ui.global::<Shell>().set_clock_text(now.into());
                    }
                };
                tick();
                let timer = Timer::default();
                timer.start(TimerMode::Repeated, Duration::from_secs(1), tick);
                timer
            }
        }
    };
}

/// Writes the module `shell_nav`: the rail, the side bar and the breadcrumbs, the same in every app that has a rail. It is
/// expanded after [`shell_glue!`](crate::shell_glue!), with the same module of Slint types.
///
/// - `NavHost`: what an app says about its pages: where an area, a side bar row and a breadcrumb lead.
/// - `fill_rail`: the rail, the phone's tabs with More, and the areas under More.
/// - `show_area`: the rail area on screen and its side bar.
/// - `wire_nav`: answers the rail, phone tab, More, side bar and breadcrumb callbacks of `Shell`.
///
/// ```ignore
/// rimelight_shell::shell_nav!(crate::generated);
/// use shell_nav::{NavHost, ShownArea, fill_rail, show_area, wire_nav};
/// ```
#[macro_export]
macro_rules! shell_nav {
    ($($ui:ident)::+) => {
        pub(crate) mod shell_nav {
            use ::std::rc::Rc;

            use ::slint::{ComponentHandle as _, ModelRc, VecModel};

            use super::shell_glue::TabHost;
            use $($ui)::+::{AppWindow, RailItem, Shell, SidebarItem};

            /// The app behind the rail. Areas are named by their place on it.
            pub(crate) trait NavHost: TabHost {
                /// The areas with a tab on a phone, in tab order. The others are listed under More.
                const PHONE_TABS: &'static [usize];

                /// Shows `route` in the focused tab.
                fn open_page(&self, route: &str);

                /// The page the rail button of `area` opens.
                fn area_route(&self, area: usize) -> Option<String>;

                /// The page of row `row` of the side bar on screen. `None` for a heading.
                fn row_route(&self, row: usize) -> Option<String>;

                /// The page the breadcrumb at `crumb` of the focused page leads to.
                fn crumb_route(&self, crumb: usize) -> Option<String>;

                /// The rail button of an area with no page to open.
                fn area_without_page(&self, _area: usize) {}

                /// A pick under More.
                fn pick_more(&self, area: usize) {
                    self.open_area(area);
                }

                /// Opens the first page of `area`.
                fn open_area(&self, area: usize) {
                    match self.area_route(area) {
                        Some(route) => self.open_page(&route),
                        None => self.area_without_page(area),
                    }
                }
            }

            /// The areas under More: every area with no phone tab, in rail order.
            fn under_more(count: usize, phone: &'static [usize]) -> impl Iterator<Item = usize> {
                (0..count).filter(move |area| !phone.contains(area))
            }

            /// Fills the rail with `areas`, the phone's tabs with those of `H::PHONE_TABS` and then `more`, and the More list
            /// with the other areas.
            pub(crate) fn fill_rail<H: NavHost>(ui: &AppWindow, areas: &[RailItem], more: RailItem) {
                let pick = |at: usize| areas.get(at).cloned();
                let mut tabs: Vec<RailItem> = H::PHONE_TABS.iter().filter_map(|&at| pick(at)).collect();
                tabs.push(more);
                let rest: Vec<RailItem> = under_more(areas.len(), H::PHONE_TABS).filter_map(pick).collect();
                let shell = ui.global::<Shell>();
                shell.set_rail_items(ModelRc::new(VecModel::from(areas.to_vec())));
                shell.set_tab_items(ModelRc::new(VecModel::from(tabs)));
                shell.set_more_areas(ModelRc::new(VecModel::from(rest)));
            }

            /// An area as the side bar shows it.
            pub(crate) struct ShownArea<'a> {
                /// Its place on the rail.
                pub index: usize,
                pub title: &'a str,
                /// A Lucide icon name.
                pub icon: &'a str,
                pub rows: Vec<SidebarItem>,
                /// The row to highlight.
                pub selected: Option<usize>,
            }

            /// Puts `area` on screen: its place on the rail and the phone's tabs, and its side bar.
            pub(crate) fn show_area<H: NavHost>(ui: &AppWindow, area: ShownArea<'_>) {
                let shell = ui.global::<Shell>();
                shell.set_shell_area(area.index as i32);
                let tab = H::PHONE_TABS.iter().position(|&at| at == area.index);
                shell.set_tab_selected(tab.map_or(-1, |at| at as i32));
                shell.set_sidebar_title(area.title.into());
                shell.set_sidebar_icon(area.icon.into());
                shell.set_sidebar_rows(ModelRc::new(VecModel::from(area.rows)));
                shell.set_sidebar_selected(area.selected.map_or(-1, |row| row as i32));
            }

            /// Answers the shell's rail, phone tab, More, side bar and breadcrumb callbacks. They hold `host` weakly. A
            /// callback names a place from 0; -1 is none.
            pub(crate) fn wire_nav<H: NavHost>(ui: &AppWindow, host: &Rc<H>) {
                let shell = ui.global::<Shell>();
                $crate::shell_on!(shell, host, on_rail_activated, |host, index| {
                    if let Ok(area) = usize::try_from(index) {
                        host.open_area(area);
                    }
                });
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_tab_activated, |host, index| {
                    let area = usize::try_from(index).ok().and_then(|at| H::PHONE_TABS.get(at));
                    match area {
                        Some(&area) => host.open_area(area),
                        // The tab after the last area is More: it opens the list in the drawer.
                        None => {
                            if let Some(ui) = weak.upgrade() {
                                ui.global::<Shell>().set_more_view(true);
                                ui.global::<Shell>().set_drawer_open(true);
                            }
                        }
                    }
                });
                let weak = ui.as_weak();
                $crate::shell_on!(shell, host, on_more_area_activated, |host, index| {
                    let Some(ui) = weak.upgrade() else { return };
                    let count = ::slint::Model::row_count(&ui.global::<Shell>().get_rail_items());
                    let area = usize::try_from(index)
                        .ok()
                        .and_then(|at| under_more(count, H::PHONE_TABS).nth(at));
                    if let Some(area) = area {
                        host.pick_more(area);
                    }
                });
                $crate::shell_on!(shell, host, on_sidebar_activated, |host, index| {
                    if let Some(route) = usize::try_from(index).ok().and_then(|row| host.row_route(row)) {
                        host.open_page(&route);
                    }
                });
                // Ctrl+click, Cmd+click or a middle-button click on a row.
                $crate::shell_on!(shell, host, on_sidebar_opened_in_new_tab, |host, index| {
                    if let Some(route) = usize::try_from(index).ok().and_then(|row| host.row_route(row)) {
                        host.open_new_tab(&route);
                    }
                });
                $crate::shell_on!(shell, host, on_crumb_activated, |host, index| {
                    if let Some(route) = usize::try_from(index).ok().and_then(|at| host.crumb_route(at)) {
                        host.open_page(&route);
                    }
                });
            }
        }
    };
}
