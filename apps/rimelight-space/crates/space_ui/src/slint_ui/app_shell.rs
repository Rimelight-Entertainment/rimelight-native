//! App shell wiring (S9.4; PLAN 6.1). The window `apps/desktop` opens: rail and sidebar from the
//! `space_nav` manifest, a placeholder page per route, the shell screens (About, Report Issue, Settings), the command
//! palette (Ctrl+K), the theme switch, the toast stack and the status bar. The markup is `ui/app.slint`; this module
//! fills its models and answers its callbacks.
//!
//! Page header (SF.4; IA section 6): the breadcrumbs are Area, Section, Page.
//!
//! The page tabs, the split view, the workspaces, the shortcuts, the toasts and the clock are the shared shell's
//! (`rimelight_shell::shell_glue!`). This module adds what is Space's own: the address bar ([`Tabs`]) and how a page is shown
//! ([`Host`]).

use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use drive_ui::SearchHit;
use slint::{
    CloseRequestResponse, ComponentHandle as _, Model as _, ModelRc, Timer, TimerMode, VecModel,
};
use space_nav::{Area, Page, Template, format_view_route, pages_in, parse, quick};

use crate::slint_ui::chat_sidebar::{self, Action};
use crate::slint_ui::clipboard;
use crate::slint_ui::content;
use crate::slint_ui::drive_page;
use crate::slint_ui::glue::theme as slint_theme;
use crate::slint_ui::history;
use crate::slint_ui::palette::{self, Entry};
use crate::slint_ui::routes::SpaceRoutes;
use crate::slint_ui::shell::{
    icon, is_heading, listed_route, sidebar_entries, sidebar_rows, toggle_heading,
};
use crate::slint_ui::webviews::WebHost;
use crate::slint_ui::workspace::{MemoryStore, Saver, Store, Workspaces, startup};
use crate::slint_ui::{
    AppWindow, BreadcrumbItem, CommandItem, HomeState, Icons, MenuItem, ProjectChoice,
    QuickCategory, QuickItem, RailItem, Shell, TrayAction, WindowCtl,
};
use crate::theme::ThemeMode;
use canvas_ui::list::{self as canvas_list, CanvasList};
use canvas_ui::page::{self as canvas_page, CanvasPage};
use rimelight_shell::desk::PageHeader;
use rimelight_shell::tabs::{TabMenuRow, action, rule};
use rimelight_shell::window_close::{CloseAction, CloseInputs, close_action};
use rimelight_ui_kit::toast::{Toast, Tone};
use shell_glue::{TabHost, Toasts, menu_items, start_clock, wire_tabs, wire_window_keys};
use space_area_admin::{organisation, roles, types_tags, users};
use space_area_company::departments::{self, Departments};
use space_area_company::employees::{self, Employees};
use space_area_company::locations::{self, Locations};
use space_area_company::profile::{self, PHOTO_NATIVE, Profile};
use space_area_company::team::{self, TeamPage};
use space_area_company::teams::{self, Teams};
use space_area_home::dashboard::{self as home_dashboard, Home};
use space_area_projects::create_project;
use space_area_projects::issue::{self, IssueDetail};
use space_area_projects::issues::{self, Issues, can_create};
use space_area_projects::new_issue::{self, NewIssue};
use space_area_projects::new_sprint;
use space_area_projects::overview::{self, Overview};
use space_page_kit::page_data::{self, DataCell, DataSource};
use space_page_kit::projects;

/// The route shown when the start route is not a known page.
const FALLBACK_ROUTE: &str = "/home";

/// The areas with a tab on a phone, in tab order (PLAN 6.2; IA section 8). The tab after them is More, which opens the drawer.
pub const PHONE_TABS: [Area; 4] = [Area::Home, Area::Chat, Area::Projects, Area::Company];

/// The areas with no phone tab, in nav order: they are listed in the More drawer (OQ24). The tabs are [`PHONE_TABS`].
pub fn more_areas() -> Vec<Area> {
    Area::ALL
        .iter()
        .copied()
        .filter(|area| !PHONE_TABS.contains(area))
        .collect()
}

/// The label and icon of the More tab.
const MORE_LABEL: &str = "More";
const MORE_ICON: &str = "ellipsis";

/// The window with its pages. Keep it alive while the window runs: dropping it stops the tabs, the toasts and the clock.
pub struct App {
    pub ui: AppWindow,
    /// The id of the last quick action item picked (`space_nav::quick`). Nothing acts on it yet (no create dialogs).
    pub last_quick_pick: Rc<RefCell<Option<String>>>,
    /// The page data slot (SP.3b): the session driver fills it when the window is attached to a session.
    pub data: DataCell,
    /// Home > Dashboard (S2): the Assigned to me and Recent canvases cards.
    pub home: Home<AppWindow>,
    /// Company > Employees (SP.3b).
    pub employees: Employees<AppWindow>,
    /// Company > Employees > one person's profile (SP.3c).
    pub profile: Profile<AppWindow>,
    /// Company > Teams: the team list and the org chart (SP.3d).
    pub teams: Teams<AppWindow>,
    /// Company > Teams > one team (SP.3d).
    pub team: TeamPage<AppWindow>,
    /// Company > Departments (SP.3d).
    pub departments: Departments<AppWindow>,
    /// Company > Locations.
    pub locations: Locations<AppWindow>,
    /// Canvas page at `/home/canvases/{id}` and `/p/{KEY}/canvases/{id}` (CV.6): the editor and its live room.
    pub canvas: CanvasPage,
    /// Canvas lists at `/home/canvases` and `/p/{KEY}/canvases` (CV.6).
    pub canvas_list: CanvasList<AppWindow>,
    /// Admin > Users (SP.3e).
    pub admin_users: space_area_admin::users::Page<AppWindow>,
    /// Admin > Organisation (SP.3e).
    pub admin_org: space_area_admin::organisation::Page<AppWindow>,
    /// Admin > Roles (SP.3e).
    pub admin_roles: space_area_admin::roles::Page<AppWindow>,
    /// Projects > Overview: the summary of one project at `/p/:key`.
    pub overview: Overview<AppWindow>,
    /// Projects > Issues: the issue list of one project (S1.3).
    pub issues: Issues<AppWindow>,
    /// Projects > Issue: one issue at `/p/:key/issues/:id` (S1.3, part 3).
    pub issue: IssueDetail<AppWindow>,
    /// Projects > New issue (S1.5c): the dialog, opened by the issues page and the quick action.
    pub new_issue: NewIssue<AppWindow>,
    host: Rc<Host>,
    /// Returns the content web views after a popup closes (CMS.6). Dropping it stops the ticks.
    _web_timer: Timer,
    /// Feeds the status bar clock once a second. Dropping it stops the clock.
    _clock: Timer,
}

impl App {
    /// The browser moved to `location` (its pathname with the `?view=` query): Back or Forward in the browser (planned
    /// feature A3). The active tab lands on that route without a new address bar entry. Call it from the popstate event.
    pub fn location_changed(&self, location: &str) {
        self.host.tabs.land(&self.ui, location);
    }

    /// Saves the open workspaces now, when they changed since the last save (planned feature B3). Called on exit: the desktop
    /// window's close request does it, and so do the web page's hide events and the Android pause and stop events.
    pub fn flush(&self) {
        self.host.tabs.flush();
    }

    /// The saved text of the open workspaces as they are now (see [`Workspaces::encode`]).
    pub fn state_text(&self) -> Result<String, String> {
        self.host.tabs.workspaces().encode()
    }

    /// Shows or hides the in-app workspace strip (planned feature B3b). The web hides it, since the browser's tabs do that job
    /// (`PROJECT.md section 6.6` part B, P5). The workspaces, their saving and the shortcuts are the same either way. Call it
    /// before the event loop runs.
    pub fn show_workspace_strip(&self, show: bool) {
        self.ui.global::<Shell>().set_show_workspace_strip(show);
    }
}

/// Where the active tab's route is shown in the browser address bar (planned feature A3). The web app writes the address
/// bar; the desktop and Android builds pass [`NoLocation`].
pub trait Location {
    /// A new step: the address bar gets a new history entry for `route` (a location from [`history::location_from_route`]).
    fn push(&self, route: &str);
    /// The current entry changes to `route`, with no new entry.
    fn replace(&self, route: &str);
}

/// A [`Location`] that writes nothing, for the builds without an address bar.
pub struct NoLocation;

impl Location for NoLocation {
    fn push(&self, _route: &str) {}
    fn replace(&self, _route: &str) {}
}

/// How a route change reaches the address bar: a new entry, or the current entry replaced (Back and Forward inside the app).
#[derive(Clone, Copy)]
enum UrlStep {
    Push,
    Replace,
}

rimelight_shell::shell_glue!(crate::slint_ui, SpaceRoutes);

/// The window's page tabs (`shell_glue::Tabs`) with the browser address bar, which follows the focused one.
struct Tabs {
    strip: Rc<shell_glue::Tabs>,
    ui: slint::Weak<AppWindow>,
    location: Rc<dyn Location>,
    /// The route the address bar shows last, so a change is written once.
    last_url: RefCell<String>,
    /// True while the browser lands the tab (a Back or Forward, or the start): the address bar already shows that location,
    /// so no new entry is written for it.
    landing: Cell<bool>,
}

impl Deref for Tabs {
    type Target = shell_glue::Tabs;

    fn deref(&self) -> &Self::Target {
        &self.strip
    }
}

impl Tabs {
    /// The tabs of `workspaces`, saved through `saver`, that write the focused route to `location`.
    fn new(
        ui: &AppWindow,
        location: Rc<dyn Location>,
        workspaces: Workspaces,
        saver: Saver,
    ) -> Rc<Self> {
        Rc::new(Self {
            strip: shell_glue::Tabs::new(ui, workspaces, saver, page_header),
            ui: ui.as_weak(),
            location,
            last_url: RefCell::default(),
            landing: Cell::new(false),
        })
    }

    /// Saves the workspaces now, with the rail area and the sidebar row on screen. Called on exit.
    fn flush(&self) {
        self.keep_shell();
        self.strip.flush();
    }

    /// Keeps the rail area and the sidebar row on screen in the active workspace: a switch back to it shows them again.
    fn keep_shell(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let area = shell_area_of(&ui);
        let selected = ui.global::<Shell>().get_sidebar_selected();
        let mut workspaces = self.workspaces_mut();
        if let Some(at) = workspaces.active()
            && let Some(tab) = workspaces.get_mut(at)
        {
            tab.set_area(area);
            tab.set_sidebar_selected(selected);
        }
    }

    /// Lands the active tab on the route for a browser `location` (a popstate). The address bar is not written for it, since
    /// it already shows the location. An unknown location shows Home, and the address bar is replaced with that route.
    fn land(&self, ui: &AppWindow, location: &str) {
        let route = history::route_from_location(location);
        let Some(matched) = parse(&route) else {
            return;
        };
        self.landing.set(true);
        self.ensure_workspace();
        if show_route(ui, &route) {
            self.edit(|pages| pages.land(&route, matched.page.title));
            self.sync_with(UrlStep::Replace);
        }
        self.landing.set(false);
        if route != location {
            self.location.replace(&route);
        }
    }

    /// Writes the active route to the address bar as the current entry, with no new entry. The start writes nothing through
    /// [`Tabs::record_url`] (it is a landing), so the build calls this once when it is done.
    fn write_location(&self) {
        let Some(route) = self.active_route() else {
            return;
        };
        *self.last_url.borrow_mut() = route.clone();
        if let Some(location) = history::location_from_route(&route) {
            self.location.replace(&location);
        }
    }

    /// Writes the active route to the address bar when it changed since the last write. A landing writes nothing.
    fn record_url(&self, step: UrlStep) {
        let Some(route) = self.active_route() else {
            return;
        };
        if *self.last_url.borrow() == route {
            return;
        }
        *self.last_url.borrow_mut() = route.clone();
        if self.landing.get() {
            return;
        }
        let Some(location) = history::location_from_route(&route) else {
            return;
        };
        match step {
            UrlStep::Push => self.location.push(&location),
            UrlStep::Replace => self.location.replace(&location),
        }
    }

    /// Draws the tabs and the workspaces after the focused page changed, and shows its route in the address bar as a new entry.
    fn sync(&self) {
        self.sync_with(UrlStep::Push);
    }

    /// [`Tabs::sync`] with the address bar step given: Back and Forward inside the app replace the entry instead.
    fn sync_with(&self, step: UrlStep) {
        self.keep_shell();
        self.strip.sync();
        FOCUSED_ROUTE.with(|cell| *cell.borrow_mut() = self.active_route().unwrap_or_default());
        self.record_url(step);
    }
}

/// The window behind the shared tab, group and workspace actions.
struct Host {
    ui: slint::Weak<AppWindow>,
    tabs: Rc<Tabs>,
    toasts: Rc<Toasts>,
}

impl TabHost for Host {
    fn tabs(&self) -> &shell_glue::Tabs {
        &self.tabs
    }

    fn show_active(&self) {
        if let Some(ui) = self.ui.upgrade() {
            show_active(&ui, &self.tabs);
        }
    }

    fn open_new_tab(&self, route: &str) {
        if let Some(ui) = self.ui.upgrade() {
            open_in_new_tab(&ui, &self.tabs, route);
        }
    }

    /// Copies the web link of `route`. The toast follows the outcome: at once on desktop and Android, and when the browser
    /// answers on the web.
    fn copy_link(&self, route: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let toasts = self.toasts.clone();
        clipboard::write_link(&ui, &history::link_for(route), move |copied| {
            let (tone, title) = clipboard::copy_toast(copied);
            toasts.show(Toast::new(tone, title, "Close"));
        });
    }

    fn show_step(&self) {
        if let (Some(ui), Some(route)) = (self.ui.upgrade(), self.tabs.active_route()) {
            show_route(&ui, &route);
            self.tabs.sync_with(UrlStep::Replace);
        }
    }

    fn leave_workspace(&self) {
        self.tabs.keep_shell();
    }

    fn show_workspace(&self) {
        if let Some(ui) = self.ui.upgrade() {
            restore_shell(&ui, &self.tabs);
        }
    }
}

/// The rail area on screen (the index in `shell-area`).
fn shell_area_of(ui: &AppWindow) -> Area {
    Area::ALL
        .get(ui.global::<Shell>().get_shell_area().max(0) as usize)
        .copied()
        .unwrap_or(Area::Home)
}

/// Shows the active workspace on screen: its active page, or, when it has no page, its rail area with no row picked. The
/// sidebar selection the workspace kept is used when its page is in that area. With no workspace open the page area is
/// cleared (the window shows the empty state, see `Shell.no-workspace`). The URL is replaced, not pushed.
fn restore_shell(ui: &AppWindow, tabs: &Tabs) {
    let kept = {
        let workspaces = tabs.workspaces();
        workspaces
            .active()
            .and_then(|at| workspaces.get(at))
            .map(|tab| (tab.area(), tab.sidebar_selected()))
    };
    let Some((area, selected)) = kept else {
        clear_page(ui);
        tabs.sync_with(UrlStep::Replace);
        return;
    };
    match tabs.active_route() {
        Some(route) if show_route(ui, &route) => {
            let page_area = parse(&route).map(|matched| matched.page.area);
            if page_area == Some(area) {
                ui.global::<Shell>().set_sidebar_selected(selected);
            }
        }
        _ => {
            clear_page(ui);
            if area == Area::Chat {
                show_chat_area(ui);
            } else {
                show_area_tree(ui, area);
            }
        }
    }
    tabs.sync_with(UrlStep::Replace);
}

thread_local! {
    /// The route of the focused page tab, as the last strip sync left it. Empty when no tab is focused.
    static FOCUSED_ROUTE: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The route of the focused page tab (the one a window-wide action such as a file drop goes to), or empty when none is
/// open. Set by [`Tabs::sync_with`], which every navigation, tab change and close runs, so it follows the focus as the page changes.
pub fn focused_route() -> String {
    FOCUSED_ROUTE.with(|cell| cell.borrow().clone())
}

thread_local! {
    /// "Keep running in the tray" (the desktop app sets it, on by default). Read when the window is built.
    static TRAY_SETTING: Cell<bool> = const { Cell::new(false) };
    /// The tray icon was created (Windows). Slint does not report a failed icon; see the rimelight_shell tray notes.
    static TRAY_LIVE: Cell<bool> = const { Cell::new(false) };
    /// A real quit (the tray's Quit): the close quits instead of hiding.
    static QUITTING: Cell<bool> = const { Cell::new(false) };
    /// The first-close message shows once per run.
    static TRAY_NOTICE: Cell<bool> = const { Cell::new(false) };
    /// The tray icon, kept for the life of the app.
    static TRAY: RefCell<Option<crate::slint_ui::SpaceTray>> = const { RefCell::new(None) };
}

/// Sets whether closing the main window keeps the app in the tray. The desktop app calls it before [`build_with_store`].
pub fn set_tray_setting(on: bool) {
    TRAY_SETTING.with(|s| s.set(on));
}

fn close_inputs() -> CloseInputs {
    CloseInputs {
        tray_setting: TRAY_SETTING.with(Cell::get),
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
        Tone::Info,
        "Rimelight Space is still running in the system tray. Choose Quit there to close it.",
    );
}

fn show_main(ui: &AppWindow) {
    let _ = ui.show();
    #[cfg(windows)]
    rimelight_platform::focus_window(ui.window());
}

/// Creates the tray icon when the setting is on: Open, New Email and Quit. `flush` saves the workspaces before a real quit.
/// Windows only in effect: elsewhere the tray component has no icon, so the window keeps closing as before.
fn start_tray(ui: &AppWindow, flush: impl Fn() + 'static) {
    if !cfg!(windows) || !TRAY_SETTING.with(Cell::get) {
        return;
    }
    let Ok(tray) = crate::slint_ui::SpaceTray::new() else {
        return;
    };
    tray.set_tray_actions(tray_actions(&quick_categories(
        !projects::editable().is_empty(),
    )));
    let open_weak = ui.as_weak();
    tray.on_open_requested(move || {
        if let Some(ui) = open_weak.upgrade() {
            show_main(&ui);
        }
    });
    // A pick runs the same action as the quick action menu's item.
    let action_weak = ui.as_weak();
    tray.on_action_requested(move |id| {
        if let Some(ui) = action_weak.upgrade() {
            show_main(&ui);
            ui.global::<Shell>().invoke_quick_item_picked(id);
        }
    });
    tray.on_quit_requested(move || {
        flush();
        QUITTING.with(|q| q.set(true));
        let _ = slint::quit_event_loop();
    });
    if tray.show().is_ok() {
        TRAY_LIVE.with(|t| t.set(true));
        TRAY.with(|t| *t.borrow_mut() = Some(tray));
    }
}

/// Runs the event loop of a window built with [`build_with_store`]. It keeps running with the window hidden, and ends only
/// on a real quit. `show` false starts hidden in the tray (`--background`); with no tray the window always shows, so the
/// app is never left running with nothing to reach.
pub fn run_built(app: &App, show: bool) -> Result<(), slint::PlatformError> {
    if show || !TRAY_LIVE.with(Cell::get) {
        app.ui.show()?;
    }
    slint::run_event_loop_until_quit()
}

/// Opens the shell with `mode`, the workspaces loaded from `store`, and runs the event loop until the window closes. `start` is
/// the deep link to open (a concrete route, for example `/home/tasks`), or `None` for no deep link.
pub fn run(
    start: Option<&str>,
    mode: ThemeMode,
    store: Rc<dyn Store>,
) -> Result<(), slint::PlatformError> {
    let app = build_with_store(start, mode, Rc::new(NoLocation), store)?;
    app.ui.run()
}

/// Builds the window with `start` as the start route, nothing saved (an in-memory store), and wires every callback. Does not
/// show the window or run the loop. The active route is not written to any address bar. For tests.
pub fn build(start: &str, mode: ThemeMode) -> Result<App, slint::PlatformError> {
    build_with_store(
        Some(start),
        mode,
        Rc::new(NoLocation),
        Rc::new(MemoryStore::default()),
    )
}

/// Builds the window, wires every callback and starts the toast timer. Does not show the window or run the loop.
///
/// The workspaces come from `store` (see [`startup`]). When the store holds a saved state, it comes back as it was, and a
/// deep link `start` that is not the active page opens as a new page tab in the focused group of the active workspace. When
/// nothing loads (missing, corrupt or unknown version), one workspace opens `start`, or Home when there is no `start`.
///
/// The active route is written to `location` (the web address bar, planned feature A3). A browser Back or Forward then
/// calls [`App::location_changed`]. Changes are saved about a second later (`rimelight_shell::desk::SAVE_DELAY`), and the window's close
/// request saves at once.
pub fn build_with_store(
    start: Option<&str>,
    mode: ThemeMode,
    location: Rc<dyn Location>,
    store: Rc<dyn Store>,
) -> Result<App, slint::PlatformError> {
    let ui = AppWindow::new()?;
    // The canvas routes are Space's (`/home/canvases`, `/p/{KEY}/canvases`), set before the canvas pages are wired.
    canvas_ui::set_route_scheme(canvas_ui::RouteScheme::Space);
    // The page data slot and the Employees page. Wired before the start route opens, so its first load is not missed.
    let data: DataCell = Rc::default();
    let home = home_dashboard::wire(&ui, data.clone());
    let employees = employees::wire(&ui, data.clone());
    let profile = profile::wire(&ui, data.clone());
    let teams_page = teams::wire(&ui, data.clone());
    let team_page = team::wire(&ui, data.clone());
    let departments_page = departments::wire(&ui, data.clone());
    let locations_page = locations::wire(&ui, data.clone());
    let canvas = canvas_page::wire(&ui, data.clone());
    let canvas_lists = canvas_list::wire(&ui, data.clone());
    canvas_list::sharing::wire(&ui, &canvas_lists);
    // Assets (`/home/assets`, `/p/{KEY}/assets`, `/company/assets`): the shared drive page. Its session services start at sign-in.
    super::drive_page::wire(&ui, data.clone());
    // Admin > Content (asset tags, roles, access) and Admin > Security > Audit log: the shared drive admin editors and audit log.
    super::drive_page::wire_admin(&ui);
    let admin_users = users::wire(&ui, data.clone());
    let admin_org = organisation::wire(&ui, data.clone());
    let admin_roles = roles::wire(&ui, data.clone());
    // Home > Mail (`/mail`): the shared Mail page. Its session hooks are installed here for the session driver and the
    // quick action's "New Email".
    let mail = space_area_home::mail::wire(&ui, data.clone());
    space_area_home::mail::install(mail);
    // Home > Tasks (`/home/tasks`): the window's slot. Its page is built at each session start (`tasks_session_started`).
    TASKS.with(|slot| {
        *slot.borrow_mut() = Some(TasksSlot {
            ui: ui.as_weak(),
            data: data.clone(),
            page: None,
            quick: None,
        });
    });
    // Home > Notebook (`/home/notebook`): the window's slot. Its pages are built at each session start (`notebook_session_started`).
    NOTEBOOK.with(|slot| {
        *slot.borrow_mut() = Some(NotebookSlot {
            ui: ui.as_weak(),
            data: data.clone(),
            notes: None,
            notebooks: None,
        });
    });
    // Attachment previews (desktop): downloads go through the Home session.
    #[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
    crate::slint_ui::attachment_preview::install(
        &ui,
        std::rc::Rc::new(
            |message_id: &str, id: &str, done: space_area_home::mail::AttachmentDone| {
                space_area_home::mail::download_attachment(message_id, id, done)
            },
        ),
    );
    types_tags::wire(&ui, data.clone());
    space_area_management::settings::wire(&ui, data.clone());
    space_area_management::members::wire(&ui, data.clone());
    let overview = overview::wire(&ui, data.clone());
    let issues = issues::wire(&ui, data.clone());
    let new_issue = new_issue::wire(&ui, data.clone());
    let issue = issue::wire(&ui, data.clone(), issues.keys(), new_issue.clone());
    new_sprint::wire(&ui, data.clone());
    wire_projects(&ui, data.clone());
    wire_create_project(&ui, data.clone());
    // The page tab menu is a ContextMenu, which reads its rows through the MenuNav callbacks.
    crate::slint_ui::glue::style::menu_rules::wire_nav(&ui.global::<crate::slint_ui::MenuNav>());
    // Every Select (pickers on the admin pages and forms) reads its label and its keyboard search through SelectNav.
    crate::slint_ui::glue::style::select_rules::wire_nav(
        &ui.global::<crate::slint_ui::SelectNav>(),
    );
    // The ColorPicker's Hex field parses its text through ColorHex (every ColorPicker and ColorField in the shell).
    crate::slint_ui::glue::style::color_rules::wire_hex(&ui.global::<crate::slint_ui::ColorHex>());
    ui.global::<Shell>()
        .set_about_version(env!("CARGO_PKG_VERSION").into());
    slint_theme::set_mode(&ui, mode.into());
    sync_menu_theme(mode);
    // Placeholders until the session has a person.
    ui.global::<Shell>().set_user_name("You".into());
    ui.global::<Shell>().set_user_initials("Y".into());
    ui.global::<Shell>().set_user_email("you@rimelight".into());

    let rail: Vec<RailItem> = Area::ALL
        .iter()
        .map(|area| RailItem {
            label: area.title().into(),
            icon: icon(&ui.global::<Icons>(), area.icon()),
        })
        .collect();
    ui.global::<Shell>()
        .set_rail_items(ModelRc::new(VecModel::from(rail)));

    let mut tabs: Vec<RailItem> = PHONE_TABS
        .iter()
        .map(|area| RailItem {
            label: area.title().into(),
            icon: icon(&ui.global::<Icons>(), area.icon()),
        })
        .collect();
    tabs.push(RailItem {
        label: MORE_LABEL.into(),
        icon: icon(&ui.global::<Icons>(), MORE_ICON),
    });
    ui.global::<Shell>()
        .set_tab_items(ModelRc::new(VecModel::from(tabs)));

    let more: Vec<RailItem> = more_areas()
        .iter()
        .map(|area| RailItem {
            label: area.title().into(),
            icon: icon(&ui.global::<Icons>(), area.icon()),
        })
        .collect();
    ui.global::<Shell>()
        .set_more_areas(ModelRc::new(VecModel::from(more)));

    ui.global::<Shell>().set_mac_keys(cfg!(target_os = "macos"));
    ui.global::<Shell>()
        .set_project_choices(project_choices(""));
    refresh_quick_categories(&ui);

    let (workspaces, saver, loaded) = startup(store);
    let open = Tabs::new(&ui, location, workspaces, saver);
    // The utility language (`Ui`, `Router`), once per window. A Router link opens in the active page tab, as a sidebar pick does.
    let weak = ui.as_weak();
    let router_tabs = open.clone();
    super::glue::style::install_ui_strings(&ui, false);
    super::glue::style::install_ui(&ui, move |href| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &router_tabs, href);
        }
    });
    // The start is a landing: the address bar is written once, at the end (see `write_location`), not per step.
    open.landing.set(true);
    if loaded {
        // The saved workspaces come back as they were. A deep link opens as a new page tab, unless it is the active page.
        restore_shell(&ui, &open);
        if let Some(route) = start
            && open.active_route().as_deref() != Some(route)
        {
            open_in_new_tab(&ui, &open, route);
        }
    } else if !start.is_some_and(|route| open_tab(&ui, &open, route)) {
        open_tab(&ui, &open, FALLBACK_ROUTE);
    }
    open.landing.set(false);
    open.write_location();

    let mode = Rc::new(Cell::new(mode));
    let toasts = Toasts::start(&ui);
    let clock = start_clock(&ui);
    let host = Rc::new(Host {
        ui: ui.as_weak(),
        tabs: open.clone(),
        toasts,
    });
    wire_tabs(&ui, &host);
    wire_navigation(&ui, &host);
    wire_palette(&ui, open.clone());
    super::keymap::load();
    super::keymap::wire_settings(&ui);
    refresh_shortcuts(&ui);
    wire_window_keys(&ui, super::keymap::WINDOW_SCOPE, |_| false);
    wire_theme(&ui, mode);
    let last_quick_pick = wire_quick_action(&ui, canvas_lists.clone());

    // The exit save: closing the window saves the workspaces at once. Then the close decision (rimelight_shell): the window
    // hides into the tray, or the app quits.
    let exit_tabs = Rc::downgrade(&open);
    ui.window().on_close_requested(move || {
        if let Some(tabs) = exit_tabs.upgrade() {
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
    let tray_tabs = Rc::downgrade(&open);
    start_tray(&ui, move || {
        if let Some(tabs) = tray_tabs.upgrade() {
            tabs.flush();
        }
    });

    // Content (CMS.6): the content pages wire for their route when they open. `web` holds the native web views of the editor's
    // web-only blocks, which no app supplies yet (UNSURE: the attach needs the desktop window handle, see webviews.rs).
    let web = Rc::new(RefCell::new(WebHost::new(ui.as_weak())));
    let content_cx = Rc::new(content::Context {
        data: data.clone(),
        web: web.clone(),
    });
    ui.on_content_kind(|route| content::kind(route.as_str()).into());
    let content_weak = ui.as_weak();
    let content_open = content_cx.clone();
    ui.on_content_opened(move |route| {
        if let Some(ui) = content_weak.upgrade() {
            content::open(&ui, &content_open, route.as_str());
        }
    });
    let web_tick = web.clone();
    let web_timer = Timer::default();
    web_timer.start(TimerMode::Repeated, Duration::from_millis(16), move || {
        web_tick.borrow_mut().tick();
    });

    // Interface zoom: every slider step and every shortcut applies at once. `zoom-applied` is what the token layer reads.
    let zoom_weak = ui.as_weak();
    ui.global::<Shell>().on_zoom_changed(move |value| {
        if let Some(ui) = zoom_weak.upgrade() {
            ui.global::<Shell>().set_zoom_applied(value);
        }
    });

    Ok(App {
        ui,
        last_quick_pick,
        data,
        home,
        employees,
        profile,
        teams: teams_page,
        team: team_page,
        departments: departments_page,
        locations: locations_page,
        canvas,
        canvas_list: canvas_lists,
        admin_users,
        admin_org,
        admin_roles,
        overview,
        issues,
        issue,
        new_issue,
        host,
        _web_timer: web_timer,
        _clock: clock,
    })
}

/// The breadcrumbs of `page` at `route`: its area, then its section (a project page's middle crumb is the project's name,
/// `Projects > Grand Tale > Issues`), then the page itself.
fn page_crumbs(page: &Page, route: &str) -> Vec<String> {
    let project = project_name_crumb(page.route, route);
    let middle = project.or_else(|| page.section_info().map(|section| section.title.to_string()));
    let mut crumbs = vec![page.area.title().to_owned()];
    crumbs.extend(middle);
    crumbs.push(page.title.to_owned());
    crumbs
}

/// The page has an inspector pane.
fn has_inspector(page: &Page) -> bool {
    matches!(
        page.template(),
        Template::Detail | Template::Split | Template::Board
    )
}

/// What a tile group's header shows for the page at `route`: the values [`show_route`] sets for the focused page. Empty when
/// `route` is not a known page.
fn page_header(route: &str) -> PageHeader {
    parse(route).map_or_else(PageHeader::default, |matched| PageHeader {
        icon: matched.page.icon().to_owned(),
        title: matched.page.title.to_owned(),
        crumbs: page_crumbs(matched.page, route),
        can_share: true,
        inspector: has_inspector(matched.page),
    })
}

/// Shows the page at `route`: the rail area, the sidebar of that area with its row selected, the breadcrumbs, and the
/// placeholder. Returns false when `route` is not a known page, and then changes nothing.
pub fn show_route(ui: &AppWindow, route: &str) -> bool {
    let Some(matched) = parse(route) else {
        return false;
    };
    let page = matched.page;
    let area_index = Area::ALL.iter().position(|a| *a == page.area).unwrap_or(0);
    let area = Area::ALL[area_index];
    // The Chat area has the Teams-style tree (SF.4 scaffold); the other areas keep the flat manifest rows.
    let (rows, selected) = if area == Area::Chat {
        let tree = chat_sidebar::rows(route);
        (tree.items, tree.selected)
    } else {
        // `sidebar_rows` fills each page row's icon; `sidebar_entries` alone leaves every icon empty.
        (sidebar_rows(area), shell_selected(area, route))
    };

    let crumbs = page_crumbs(page, route)
        .into_iter()
        .map(|label| BreadcrumbItem {
            label: label.into(),
            ..Default::default()
        });

    ui.global::<Shell>().set_shell_area(area_index as i32);
    ui.global::<Shell>().set_tab_selected(
        PHONE_TABS
            .iter()
            .position(|a| *a == area)
            .map_or(-1, |index| index as i32),
    );
    set_sidebar_header(ui, area);
    ui.global::<Shell>().set_sidebar_icon(area.icon().into());
    ui.global::<Shell>()
        .set_sidebar_rows(ModelRc::new(VecModel::from(rows)));
    ui.global::<Shell>().set_sidebar_selected(selected);
    ui.set_page_crumbs(ModelRc::new(crumbs.collect::<VecModel<_>>()));
    ui.set_page_title(page.title.into());
    ui.set_page_route(route.into());
    ui.set_page_icon(icon(&ui.global::<Icons>(), page.icon()));
    ui.global::<Shell>()
        .set_share_items(menu_items(&share_rows(page.route)));
    ui.global::<Shell>()
        .set_primary_action_label(primary_action_label(page).unwrap_or_default().into());
    ui.set_inspector_available(has_inspector(page));
    set_overlay(ui, None);
    // Home > Notebook (`/home/notebook`, `/home/notebook/:id`): both pages reload each time the page opens, and a deep link
    // opens its note on the Notes tab.
    if page.route.starts_with("/home/notebook") {
        let note = matched
            .params
            .iter()
            .find(|(name, _)| name.as_str() == "id")
            .map(|(_, id)| id.clone());
        notebook_route_opened(note);
    }
    // Home > Tasks: the page reloads each time it is opened, as Personal's /tasks does.
    if page.route == "/home/tasks" {
        ui.global::<space_ui_slint::TodosState>()
            .invoke_refresh_requested();
    }
    true
}

/// The key of a project route (`/p/<key>/...`), or `None` for any other route.
fn project_key(route: &str) -> Option<&str> {
    route
        .strip_prefix("/p/")?
        .split('/')
        .next()
        .filter(|key| !key.is_empty())
}

/// The middle breadcrumb of a project page: the name of the project the route is for. `None` for a page that is not a
/// project page, or whose project is not in the list (the section's title is shown then).
fn project_name_crumb(page_route: &str, route: &str) -> Option<String> {
    if !page_route.starts_with("/p/") {
        return None;
    }
    let name = projects::name_of(project_key(route)?);
    (!name.is_empty()).then_some(name)
}

/// The label of a page's primary action (OQ21): the quick action item whose id is the page's `primary_action`, so the
/// button opens the same dialog as the quick action. `None` when the page has no primary action (every page today).
pub fn primary_action_label(page: &Page) -> Option<String> {
    let id = page.primary_action?;
    let label = quick::categories()
        .iter()
        .flat_map(|category| category.items.iter())
        .find(|item| item.id == id)
        .map_or(id, |item| item.label);
    Some(label.to_owned())
}

/// The public link pages (OQ20): the project's documents (each collection's home and pages), assets and roadmaps (canvases
/// are not public, A7). Their Share menu has the public link row.
const PUBLIC_LINK_PAGES: [&str; 10] = [
    "/p/:key/wiki",
    "/p/:key/wiki/:page",
    "/p/:key/blog",
    "/p/:key/blog/:page",
    "/p/:key/docs",
    "/p/:key/docs/:page",
    "/p/:key/legal",
    "/p/:key/legal/:page",
    "/p/:key/assets",
    "/p/:key/roadmap",
];

/// The rows of the Share menu for the page whose manifest route is `pattern` (OQ20). "Copy link" is on every page and
/// enabled (gaps D2). The public link row is on the public link pages, still disabled (not in scope).
fn share_rows(pattern: &str) -> Vec<TabMenuRow> {
    let mut rows = vec![action("copy_link", "Copy link", true)];
    if PUBLIC_LINK_PAGES.contains(&pattern) {
        rows.push(rule("share-rule"));
        rows.push(reason(
            "public_link",
            "Create public link",
            "Not available yet",
        ));
    }
    rows
}

/// A disabled row of a menu that shows its reason in the shortcut column (the Share menu's rows that are not built yet).
fn reason(id: &'static str, label: &str, why: &str) -> TabMenuRow {
    TabMenuRow {
        id,
        label: label.to_owned(),
        shortcut: why.to_owned(),
        enabled: false,
        separator: false,
    }
}

/// A shell screen that replaces the page: About, Report Issue or Settings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    About,
    Feedback,
    Report,
    Settings,
}

/// Shows one shell screen over the page, or none (`None` returns to the page). Only one is open at a time.
fn set_overlay(ui: &AppWindow, overlay: Option<Overlay>) {
    ui.global::<Shell>()
        .set_about_open(overlay == Some(Overlay::About));
    ui.global::<Shell>()
        .set_feedback_open(overlay == Some(Overlay::Feedback));
    ui.global::<Shell>()
        .set_report_open(overlay == Some(Overlay::Report));
    ui.global::<Shell>()
        .set_settings_open(overlay == Some(Overlay::Settings));
}

/// True while a shell screen (About, Give Feedback, Report Issue or Settings) is open over the page.
fn overlay_screen_open(ui: &AppWindow) -> bool {
    ui.global::<Shell>().get_about_open()
        || ui.global::<Shell>().get_feedback_open()
        || ui.global::<Shell>().get_report_open()
        || ui.global::<Shell>().get_settings_open()
}

/// Shows `route` in the active page tab: the route replaces the tab's route and is pushed onto its history (IA section 6,
/// P1). Used by a plain pick: a sidebar row, a rail area, the palette, a breadcrumb and the phone tabs. Returns false when
/// `route` is not a known page, and then changes nothing.
fn navigate_to(ui: &AppWindow, tabs: &Tabs, route: &str) -> bool {
    let Some(matched) = parse(route) else {
        return false;
    };
    if !show_route(ui, route) {
        return false;
    }
    tabs.navigate(route, matched.page.title);
    tabs.sync();
    true
}

/// Shows `route` in a new page tab, which becomes the active one (Ctrl+click, Cmd+click or a middle-button click). Returns
/// false when `route` is not a known page, and then changes nothing.
fn open_in_new_tab(ui: &AppWindow, tabs: &Tabs, route: &str) -> bool {
    let Some(matched) = parse(route) else {
        return false;
    };
    if !show_route(ui, route) {
        return false;
    }
    tabs.open_new_tab(route, matched.page.title);
    tabs.sync();
    true
}

/// Opens the start route (or the fallback) as the first page tab, or activates the tab that already shows it. Returns false
/// when `route` is not a known page, and then changes nothing.
fn open_tab(ui: &AppWindow, tabs: &Tabs, route: &str) -> bool {
    let Some(matched) = parse(route) else {
        return false;
    };
    if !show_route(ui, route) {
        return false;
    }
    tabs.open(route, matched.page.title);
    tabs.sync();
    true
}

/// A sidebar row pick at `index` in the active area. A plain pick replaces the active tab's route; `new_tab` opens the row in
/// a new tab. A Chat row takes its route from the Chat tree.
fn sidebar_pick(ui: &AppWindow, tabs: &Tabs, index: i32, new_tab: bool) {
    let area = Area::ALL
        .get(ui.global::<Shell>().get_shell_area().max(0) as usize)
        .copied()
        .unwrap_or(Area::Home);
    let row = usize::try_from(index).unwrap_or(0);
    let route = if area == Area::Chat {
        match chat_sidebar::action(row) {
            Some(Action::Open(route)) => Some(route),
            _ => None,
        }
    } else {
        sidebar_entries(area)
            .into_iter()
            .nth(row)
            .and_then(|entry| entry.route)
    };
    let Some(route) = route else {
        return;
    };
    if new_tab {
        open_in_new_tab(ui, tabs, &route);
    } else {
        navigate_to(ui, tabs, &route);
    }
}

/// Shows the focused tab after a close or another change of focus: its page, or the empty state when no tab is open.
fn show_active(ui: &AppWindow, tabs: &Tabs) {
    match tabs.active_route() {
        Some(route) => {
            show_route(ui, &route);
        }
        None => clear_page(ui),
    }
    tabs.sync();
}

/// Clears the page header for the empty state (no open tab). The rail and sidebar stay as they are,
/// with no sidebar row selected.
fn clear_page(ui: &AppWindow) {
    ui.set_page_crumbs(ModelRc::new(VecModel::<BreadcrumbItem>::default()));
    ui.set_page_title("".into());
    ui.set_page_route("".into());
    ui.global::<Shell>()
        .set_share_items(ModelRc::new(VecModel::<MenuItem>::default()));
    ui.global::<Shell>().set_primary_action_label("".into());
    ui.set_inspector_available(false);
    ui.global::<Shell>().set_sidebar_selected(-1);
    set_overlay(ui, None);
}

/// Shows the Chat area with its tree and no page (used while no Chat route parses). The rail and the sidebar change; the
/// page area clears.
fn show_chat_area(ui: &AppWindow) {
    let area_index = Area::ALL.iter().position(|a| *a == Area::Chat).unwrap_or(0);
    let tree = chat_sidebar::rows("");
    ui.global::<Shell>().set_shell_area(area_index as i32);
    set_sidebar_header(ui, Area::Chat);
    ui.global::<Shell>()
        .set_sidebar_icon(Area::Chat.icon().into());
    ui.global::<Shell>()
        .set_sidebar_rows(ModelRc::new(VecModel::from(tree.items)));
    clear_page(ui);
    ui.global::<Shell>().set_sidebar_selected(-1);
}

/// Shows `area`'s tree in the sidebar (the phone drawer, or the desktop sidebar) with no row selected and no page change.
/// The area becomes the active one, so a row pick opens its page.
fn show_area_tree(ui: &AppWindow, area: Area) {
    let area_index = Area::ALL.iter().position(|a| *a == area).unwrap_or(0);
    ui.global::<Shell>().set_shell_area(area_index as i32);
    ui.global::<Shell>().set_tab_selected(-1);
    set_sidebar_header(ui, area);
    ui.global::<Shell>().set_sidebar_icon(area.icon().into());
    ui.global::<Shell>()
        .set_sidebar_rows(ModelRc::new(VecModel::from(sidebar_rows(area))));
    ui.global::<Shell>().set_sidebar_selected(-1);
}

/// The sidebar's header for `area` (tail C3; IA section 3): the area's title, or on Projects the current project's name with
/// the project switcher on. The current project's key goes with it, for the switcher's mark.
fn set_sidebar_header(ui: &AppWindow, area: Area) {
    let switcher = area == Area::Projects;
    ui.global::<Shell>().set_sidebar_switcher(switcher);
    let title = if switcher {
        projects::current_name()
    } else {
        area.title().to_owned()
    };
    ui.global::<Shell>().set_sidebar_title(title.into());
    ui.global::<Shell>()
        .set_project_key(projects::current_key().into());
    set_current_project_picture(ui);
}

/// The header's picture: the current project's, drawn left of its name in the switcher (empty when it has none).
fn set_current_project_picture(ui: &AppWindow) {
    let picture = projects::picture(&projects::current_key());
    ui.global::<Shell>()
        .set_project_has_image(picture.is_some());
    ui.global::<Shell>()
        .set_project_image(picture.unwrap_or_default());
    ui.global::<Shell>()
        .set_project_initials(space_page_kit::person::initials(&projects::current_name()).into());
}

/// Draws the pictures that just arrived: each switcher row takes its picture (the rows keep the filter they have), and the
/// header takes the current project's.
fn refresh_project_pictures(ui: &AppWindow) {
    let rows: Vec<ProjectChoice> = ui
        .global::<Shell>()
        .get_project_choices()
        .iter()
        .map(|row| {
            let picture = projects::picture(&row.key);
            ProjectChoice {
                key: row.key.clone(),
                name: row.name.clone(),
                has_image: picture.is_some(),
                image: picture.unwrap_or_default(),
                initials: space_page_kit::person::initials(&row.name).into(),
            }
        })
        .collect();
    ui.global::<Shell>()
        .set_project_choices(ModelRc::new(VecModel::from(rows)));
    set_current_project_picture(ui);
}

/// Starts the loads of the project pictures that are not cached yet. Each one, when it arrives, draws the switcher again.
fn fetch_project_pictures(source: &Arc<DataSource>, ui: &AppWindow) {
    for path in projects::take_pictures_to_fetch() {
        let key = path.clone();
        source.fetch(
            &ui.as_weak(),
            move |api, token| async move {
                let bytes = api.avatar(&token, &path).await?;
                page_data::decode_picture(&bytes)
            },
            move |ui, result| {
                projects::picture_loaded(&key, result.ok());
                refresh_project_pictures(ui);
            },
        );
    }
}

/// The project list (S1.3, decision 0030): `GET /v1/projects` replaces the list the Projects sidebar and the switcher show.
/// The session driver asks for it when the person signs in. A failed load keeps the list the window has.
/// The Create New Project dialog: the switcher's row opens it empty, Save validates and creates the project, and a
/// successful create closes it and refreshes the project list.
fn wire_create_project(ui: &AppWindow, data: DataCell) {
    let weak = ui.as_weak();
    let open = weak.clone();
    ui.set_create_project_picture_supported(PHOTO_NATIVE);
    ui.global::<Shell>().on_project_create_requested(move || {
        if let Some(ui) = open.upgrade() {
            ui.set_create_project_key("".into());
            ui.set_create_project_name("".into());
            ui.set_create_project_description("".into());
            ui.set_create_project_error("".into());
            clear_picture(&ui);
            ui.set_create_project_show(true);
        }
    });
    let choose = weak.clone();
    let pick_data = data.clone();
    ui.on_create_project_choose_picture(move || {
        create_project::pick_picture(&pick_data, &choose, |ui, result| match result {
            Ok(create_project::PickOutcome::Cancelled) => {}
            Ok(create_project::PickOutcome::Rejected(message)) => {
                ui.set_create_project_error(message.into());
            }
            Ok(create_project::PickOutcome::Chosen(picked)) => {
                ui.set_create_project_error("".into());
                ui.set_create_project_picture_name(picked.file_name.as_str().into());
                ui.set_create_project_picture_preview(page_data::picture(&picked.preview));
                ui.set_create_project_picture_has_preview(true);
                create_project::set_picked(Some(*picked));
            }
            Err(error) => ui.set_create_project_error(create_project::error_text(&error).into()),
        });
    });
    let save = weak.clone();
    ui.on_create_project_save(move |key, name, description| {
        let Some(ui) = save.upgrade() else {
            return;
        };
        match create_project::validate(&key, &name, &description) {
            Err(message) => ui.set_create_project_error(message.into()),
            Ok(body) => {
                ui.set_create_project_error("".into());
                ui.set_create_project_creating(true);
                let picture = create_project::take_picked();
                create_project::save(&data, &save, body, picture, |ui, result| {
                    ui.set_create_project_creating(false);
                    match result {
                        Ok(created) => {
                            ui.invoke_projects_refresh();
                            match created.picture_error {
                                None => ui.set_create_project_show(false),
                                // The project exists, so the dialog stays open with the picture's error.
                                Some(message) => {
                                    clear_picture(ui);
                                    ui.set_create_project_error(
                                        format!(
                                            "The project {} was created, but its picture did not upload: {message}",
                                            created.project.key
                                        )
                                        .into(),
                                    );
                                }
                            }
                        }
                        Err(error) => {
                            ui.set_create_project_error(create_project::error_text(&error).into());
                        }
                    }
                });
            }
        }
    });
    let cancel = weak;
    ui.on_create_project_cancel(move || {
        if let Some(ui) = cancel.upgrade() {
            clear_picture(&ui);
            ui.set_create_project_show(false);
        }
    });
}

/// Forgets the picture chosen in the create dialog and clears its row.
fn clear_picture(ui: &AppWindow) {
    create_project::set_picked(None);
    ui.set_create_project_picture_name("".into());
    ui.set_create_project_picture_has_preview(false);
}

fn wire_projects(ui: &AppWindow, data: DataCell) {
    let weak = ui.as_weak();
    ui.on_projects_refresh(move || {
        let Some(source) = data.borrow().clone() else {
            return;
        };
        let pictures_source = source.clone();
        source.fetch(
            &weak,
            |api, token| async move { api.projects(&token).await },
            move |ui, result| match result {
                Ok(summaries) => {
                    let editable: Vec<String> = summaries
                        .iter()
                        .filter(|project| can_create(project.my_role.as_deref()))
                        .map(|project| project.key.clone())
                        .collect();
                    projects::set_picture_paths(&summaries);
                    projects::set_list(projects::from_summaries(summaries));
                    projects::set_editable(editable);
                    // A content page that waited for its project opens now.
                    content::projects_loaded(ui);
                    ui.global::<Shell>()
                        .set_project_choices(project_choices(""));
                    refresh_project_pictures(ui);
                    fetch_project_pictures(&pictures_source, ui);
                    refresh_projects_sidebar(ui);
                    refresh_quick_categories(ui);
                }
                Err(error) => {
                    // A content page that waits for its project shows the failure, not the loading state, with a retry.
                    let message = space_page_kit::page_data::error_text(&error);
                    projects::set_failed(message.clone());
                    content::projects_failed(ui, &message);
                }
            },
        );
    });
}

/// Draws the Projects sidebar again when it is the active area, so its rows and header follow the list.
fn refresh_projects_sidebar(ui: &AppWindow) {
    let active = usize::try_from(ui.global::<Shell>().get_shell_area())
        .ok()
        .and_then(|index| Area::ALL.get(index).copied());
    if active == Some(Area::Projects) {
        set_sidebar_header(ui, Area::Projects);
        ui.global::<Shell>()
            .set_sidebar_rows(ModelRc::new(VecModel::from(sidebar_rows(Area::Projects))));
    }
}

/// The rows of the project switcher: every project whose name or key matches `query` (tail C3, OQ9).
fn project_choices(query: &str) -> ModelRc<ProjectChoice> {
    let rows: Vec<ProjectChoice> = projects::filter(query)
        .into_iter()
        .map(|project| {
            let picture = projects::picture(&project.key);
            ProjectChoice {
                key: project.key.into(),
                initials: space_page_kit::person::initials(&project.name).into(),
                name: project.name.into(),
                has_image: picture.is_some(),
                image: picture.unwrap_or_default(),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// Makes project `key` the current one (tail C3). Every Projects row takes the new key. An active project page moves to the
/// same page of the new project, as a new step in the history. Any other active page keeps its route, and the sidebar is
/// drawn again for the new key. An unknown key changes nothing.
fn switch_project(ui: &AppWindow, tabs: &Tabs, key: &str) {
    if !projects::set_current(key) {
        return;
    }
    let route = tabs.active_route();
    let moved = route.as_deref().and_then(parse).and_then(|matched| {
        if !matched.page.route.starts_with("/p/") {
            return None;
        }
        let params: Vec<(String, String)> = matched
            .params
            .iter()
            .map(|(name, value)| {
                if name == "key" {
                    (name.clone(), key.to_owned())
                } else {
                    (name.clone(), value.clone())
                }
            })
            .collect();
        Some(format_view_route(
            matched.page.route,
            &params,
            matched.view.as_deref(),
        ))
    });
    match (moved, route) {
        (Some(moved), _) => {
            navigate_to(ui, tabs, &moved);
        }
        (None, Some(route)) => {
            show_route(ui, &route);
        }
        (None, None) => {}
    }
    tabs.sync();
}

/// The index of the sidebar row of `route` in `area`, or -1 when no row shows it (its page is missing or its section is
/// collapsed).
fn shell_selected(area: Area, route: &str) -> i32 {
    sidebar_entries(area)
        .iter()
        .position(|entry| entry.route.as_deref() == Some(route))
        .map_or(-1, |index| index as i32)
}

/// The first page of `area` that has a route, or `None` when the area has no listed page.
fn first_route(area: Area) -> Option<String> {
    sidebar_entries(area)
        .into_iter()
        .find_map(|entry| entry.route)
}

/// The first listed page of section `section` in `area`, for a breadcrumb click on the section.
fn section_route(area: Area, section: &str) -> Option<String> {
    pages_in(area)
        .find(|page| page.section == section && (!page.has_params() || page.only_key_param()))
        .map(listed_route)
}

fn wire_navigation(ui: &AppWindow, host: &Rc<Host>) {
    let tabs = &host.tabs;
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>().on_rail_activated(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let area = Area::ALL
            .get(index.max(0) as usize)
            .copied()
            .unwrap_or(Area::Home);
        if let Some(route) = first_route(area) {
            navigate_to(&ui, &open, &route);
        } else if area == Area::Chat {
            // No Chat route parses yet, so show the Chat tree without a page.
            show_chat_area(&ui);
        }
    });

    // Canvas routes (CV.6): the window asks which routes are canvases, and a canvas (a list row, or a new one) opens in the
    // same page tab.
    ui.on_is_canvas_route(|route| canvas_page::canvas_id_of(route.as_str()).is_some());
    ui.on_is_notebook_route(|route| is_notebook_route(route.as_str()));
    ui.on_is_canvas_list_route(|route| canvas_list::list_scope_of(route.as_str()).is_some());
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_canvas_open_route(move |route| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, route.as_str());
        }
    });
    // A canvas's name (on load and rename) titles its page tabs.
    let weak = ui.as_weak();
    let titled = tabs.clone();
    ui.on_canvas_title_changed(move |id, title| {
        crate::slint_ui::routes::set_canvas_name(id.as_str(), title.as_str());
        if let Some(ui) = weak.upgrade() {
            titled.retitle();
        }
    });

    // Closes the focused group's active page tab, as its close button does (CV.6b, the canvas menu's Close canvas).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_canvas_close_tab(move || {
        let Some(ui) = weak.upgrade() else { return };
        if open.close(open.active()) {
            show_active(&ui, &open);
        }
    });

    // An issue (a row of Projects > Issues, or a new one) opens in the same page tab (S1.3).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_issues_open(move |route| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, route.as_str());
        }
    });

    // A row of the Dashboard (an issue or a canvas) opens in the same page tab, and the canvases card's View all opens the
    // canvases list (S2).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<HomeState>().on_open(move |route| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, route.as_str());
        }
    });
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<HomeState>().on_view_all_canvases(move || {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, home_dashboard::CANVASES_ROUTE);
        }
    });

    // A row of Company > Employees opens that person's profile in the same page tab (SP.3b).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_employees_open(move |id| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, &employees::person_route(&id));
        }
    });

    // A manager or direct report on a profile opens that person's profile in the same page tab (SP.3c).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_profile_open_person(move |id| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, &employees::person_route(&id));
        }
    });

    // The avatar menu's Profile row opens the signed-in person's own profile (SP.3c). Nothing opens before sign-in.
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>().on_profile_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            let id = ui.get_user_id();
            if !id.is_empty() {
                navigate_to(&ui, &open, &employees::person_route(&id));
            }
        }
    });

    // Content pages (CMS.6) ask the shell to open another route (a link to a page, a review row). It opens in the active page tab.
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_navigate_requested(move |route| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, route.as_str());
        }
    });

    // Company > Teams (SP.3d): a team row or a department's team opens the team's page; a person opens their profile. Each opens in
    // the same page tab, like the employees list.
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_teams_open_team(move |id| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, &teams::team_route(&id));
        }
    });
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_dept_open_team(move |id| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, &teams::team_route(&id));
        }
    });
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_team_open_person(move |id| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, &employees::person_route(&id));
        }
    });
    let weak = ui.as_weak();
    let open = tabs.clone();
    // The org chart reports the seat it was pressed on; the seat's person opens (a seat with nobody in it is disabled).
    ui.on_teams_open_person(move |seat| {
        if let (Some(ui), Some(person)) = (weak.upgrade(), teams::person_of_seat(&seat)) {
            navigate_to(&ui, &open, &employees::person_route(&person));
        }
    });
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_dept_open_person(move |id| {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, &employees::person_route(&id));
        }
    });

    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>().on_sidebar_activated(move |index| {
        if let Some(ui) = weak.upgrade() {
            sidebar_pick(&ui, &open, index, false);
        }
    });

    // Ctrl+click, Cmd+click or a middle-button click on a row: the row opens in a new tab (P1).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>()
        .on_sidebar_opened_in_new_tab(move |index| {
            if let Some(ui) = weak.upgrade() {
                sidebar_pick(&ui, &open, index, true);
            }
        });

    // The Android system Back key (A3, gaps D7). The Slint key handler first closes the topmost Slint overlay
    // (`close-topmost-overlay`). Then this closes a shell screen (About, Report Issue, Settings), and otherwise steps the
    // active tab's history back. With none of those left it returns false, so the key goes to the system and the activity
    // finishes (the Slint Android backend does that for an unaccepted Back key).
    let weak = ui.as_weak();
    let back = host.clone();
    ui.global::<Shell>().on_system_back(move || {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if overlay_screen_open(&ui) {
            set_overlay(&ui, None);
            return true;
        }
        match history::back_key(back.tabs.can_back()) {
            history::BackKey::Step => {
                back.back();
                true
            }
            history::BackKey::System => false,
        }
    });

    // A collapsible heading or sub-row: flip its state and rebuild the rows. Chat has its own tree (its keys); every other
    // area collapses by section.
    let weak = ui.as_weak();
    ui.global::<Shell>().on_sidebar_toggled(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let area = Area::ALL
            .get(ui.global::<Shell>().get_shell_area().max(0) as usize)
            .copied()
            .unwrap_or(Area::Home);
        if area == Area::Chat {
            if let Some(Action::Toggle(key)) = chat_sidebar::action(index.max(0) as usize) {
                chat_sidebar::toggle(&key);
                let tree = chat_sidebar::rows(ui.get_page_route().as_str());
                ui.global::<Shell>()
                    .set_sidebar_rows(ModelRc::new(VecModel::from(tree.items)));
                ui.global::<Shell>().set_sidebar_selected(tree.selected);
            }
            return;
        }
        if let Some(entry) = sidebar_entries(area).into_iter().nth(index.max(0) as usize)
            && is_heading(&entry.item)
        {
            toggle_heading(area, entry.section);
            ui.global::<Shell>()
                .set_sidebar_rows(ModelRc::new(VecModel::from(sidebar_rows(area))));
            ui.global::<Shell>()
                .set_sidebar_selected(shell_selected(area, ui.get_page_route().as_str()));
        }
    });

    // Phone tabs: an area tab shows that area's first page; the More tab opens the drawer.
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>().on_tab_activated(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        match usize::try_from(index).ok().and_then(|i| PHONE_TABS.get(i)) {
            Some(area) => {
                if let Some(route) = first_route(*area) {
                    navigate_to(&ui, &open, &route);
                }
            }
            None => {
                ui.global::<Shell>().set_more_view(true);
                ui.global::<Shell>().set_drawer_open(true);
            }
        }
    });

    // A More drawer pick: that area's tree shows in the drawer, and the drawer stays open on it.
    let weak = ui.as_weak();
    ui.global::<Shell>().on_more_area_activated(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        if let Some(area) = usize::try_from(index)
            .ok()
            .and_then(|i| more_areas().get(i).copied())
        {
            show_area_tree(&ui, area);
            ui.global::<Shell>().set_more_view(false);
        }
    });

    // Breadcrumb: the area (index 0) opens its first page, the section (index 1) its first page. The page itself is the
    // last crumb and does not report clicks.
    // The project switcher (tail C3): the filter narrows its list, and a pick makes that project the current one.
    let weak = ui.as_weak();
    ui.global::<Shell>()
        .on_project_filter_changed(move |query| {
            if let Some(ui) = weak.upgrade() {
                ui.global::<Shell>()
                    .set_project_choices(project_choices(&query));
            }
        });

    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>().on_project_picked(move |key| {
        if let Some(ui) = weak.upgrade() {
            switch_project(&ui, &open, &key);
        }
    });

    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.global::<Shell>().on_crumb_activated(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(matched) = parse(ui.get_page_route().as_str()) else {
            return;
        };
        let page = matched.page;
        let current = ui.get_page_route();
        let target = if index == 0 {
            first_route(page.area)
        } else if let Some(key) = project_name_crumb(page.route, current.as_str())
            .and_then(|_| project_key(current.as_str()))
        {
            // The project crumb opens the project's overview page.
            Some(format!("/p/{key}"))
        } else {
            section_route(page.area, page.section)
        };
        if let Some(route) = target {
            navigate_to(&ui, &open, &route);
        }
    });

    // The empty state's button opens the Dashboard (the home route).
    let weak = ui.as_weak();
    let open = tabs.clone();
    ui.on_open_home_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            navigate_to(&ui, &open, FALLBACK_ROUTE);
        }
    });

    // Profile menu (and the phone More drawer): About, Report Issue and Settings each open their shell screen.
    let weak = ui.as_weak();
    ui.global::<Shell>().on_about_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            set_overlay(&ui, Some(Overlay::About));
        }
    });

    let weak = ui.as_weak();
    ui.global::<Shell>().on_submit_feedback_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            set_overlay(&ui, Some(Overlay::Feedback));
        }
    });

    let weak = ui.as_weak();
    ui.global::<Shell>().on_report_issue_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            set_overlay(&ui, Some(Overlay::Report));
        }
    });

    let weak = ui.as_weak();
    ui.global::<Shell>().on_settings_clicked(move || {
        if let Some(ui) = weak.upgrade() {
            set_overlay(&ui, Some(Overlay::Settings));
        }
    });

    // Status bar Record: an empty mock. No recording runs yet (PROJECT.md section 6.6, "Screen recording (Clips)").
    ui.on_record_clicked(|| {});

    // Full screen where the system owns the window (the web, Android): the desktop app answers it with the rest of its own frame
    // (`rimelight_platform::wire_frame!`).
    let weak = ui.as_weak();
    ui.global::<WindowCtl>().on_toggle_full_screen(move || {
        if let Some(ui) = weak.upgrade() {
            let on = !ui.window().is_fullscreen();
            ui.window().set_fullscreen(on);
            ui.global::<WindowCtl>().set_full_screen(on);
        }
    });
}

/// Rebuilds the shortcuts dialog from the running keymap (`rimelight_keymap::current`). Call it at startup and after the
/// bindings change (the settings rebind screen calls it). The page editors read the same keymap at each redraw
/// (rimelight_editor's bridge), so their block-menu labels follow the change too.
pub fn refresh_shortcuts(ui: &AppWindow) {
    ui.global::<Shell>()
        .set_shortcut_sections(super::keymap::shortcut_sections());
}

/// What a palette row opens: a page, or a file or folder found by the drive search (its drive's Assets page, then the item).
#[derive(Clone)]
enum Pick {
    Route(String),
    Drive { route: String, hit: SearchHit },
}

/// The palette's state on the UI thread: the page entries, the drive hits of the last search, what each row picks, and the
/// pending search timer. The drive search answers on another thread, so its reply is handed to the UI thread and reads this.
#[derive(Default)]
struct PaletteState {
    entries: Vec<Entry>,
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

/// The palette: Ctrl+K opens it with an empty query and every page. Typing filters the pages and, after a pause, adds the
/// files and folders the drive search finds. Up and Down move the highlight, Enter or a click opens the highlighted row, and
/// Escape closes it.
fn wire_palette(ui: &AppWindow, tabs: Rc<Tabs>) {
    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_requested(move || {
        if let Some(ui) = weak.upgrade() {
            // The entries follow the current project (tail C3), so they are read again each time the palette opens.
            PALETTE.with(|cell| {
                let mut state = cell.borrow_mut();
                state.entries = palette::entries();
                state.hits.clear();
                state.search = None;
            });
            ui.global::<Shell>().set_palette_query("".into());
            fill_palette(&ui, "");
            ui.global::<Shell>().set_palette_open(true);
        }
    });

    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_query_changed(move |query| {
        if let Some(ui) = weak.upgrade() {
            // The drive hits belong to the query they were found for, so a new query drops them until its own search answers.
            PALETTE.with(|cell| cell.borrow_mut().hits.clear());
            fill_palette(&ui, &query);
            schedule_drive_search(&ui, &query);
        }
    });

    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_picked(move |value| {
        let Some(ui) = weak.upgrade() else { return };
        // The row's value is its position. A pick on no row (a stale value) keeps the palette open.
        let pick = value
            .parse::<usize>()
            .ok()
            .and_then(|i| PALETTE.with(|cell| cell.borrow().picks.get(i).cloned()));
        let Some(pick) = pick else { return };
        ui.global::<Shell>().set_palette_open(false);
        match pick {
            Pick::Route(route) => {
                navigate_to(&ui, &tabs, &route);
            }
            Pick::Drive { route, hit } => {
                navigate_to(&ui, &tabs, &route);
                drive_page::reveal(&hit.drive_id, hit.folder, hit.item);
            }
        }
    });

    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_closed(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Shell>().set_palette_open(false);
        }
    });
}

/// Fills the palette rows for `query`: the pages that match, then the drive hits of the last search. Records what each row picks.
fn fill_palette(ui: &AppWindow, query: &str) {
    let (rows, picks) = PALETTE.with(|cell| {
        let state = cell.borrow();
        let mut rows = palette::rows_for(query, &state.entries);
        let mut picks: Vec<Pick> = rows
            .iter()
            .map(|row| Pick::Route(row.route.to_string()))
            .collect();
        for hit in &state.hits {
            // A hit whose drive has no Assets page (a project the list does not have) is not listed.
            let Some(route) = drive_page::assets_route_for_drive(&hit.drive_id) else {
                continue;
            };
            rows.push(CommandItem {
                value: picks.len().to_string().into(),
                label: hit.name.as_str().into(),
                icon: hit.icon().into(),
                description: hit.location().into(),
                route: route.as_str().into(),
                category: "".into(),
                group: "".into(),
                kbds: ModelRc::new(VecModel::default()),
                disabled: false,
            });
            picks.push(Pick::Drive {
                route,
                hit: hit.clone(),
            });
        }
        (rows, picks)
    });
    PALETTE.with(|cell| cell.borrow_mut().picks = picks);
    ui.global::<Shell>()
        .set_palette_rows(ModelRc::new(VecModel::from(rows)));
}

/// Starts the drive search for `query` once typing pauses. Each keystroke replaces the timer, which cancels the one before.
/// A query under two characters searches nothing (the drive search answers no hits for it).
fn schedule_drive_search(ui: &AppWindow, query: &str) {
    let query = query.trim().to_owned();
    let weak = ui.as_weak();
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, PALETTE_SEARCH_DELAY, move || {
        let asked = query.clone();
        let weak = weak.clone();
        drive_page::search_drives(&query, PALETTE_DRIVE_HITS, move |hits| {
            // The drive search may answer on another thread: its hits reach the palette on the UI thread.
            let _ = slint::invoke_from_event_loop(move || drive_hits_arrived(weak, asked, hits));
        });
    });
    PALETTE.with(|cell| cell.borrow_mut().search = Some(timer));
}

/// The drive search answered (UI thread). Its hits join the rows only while the palette still shows the query they were found for.
fn drive_hits_arrived(weak: slint::Weak<AppWindow>, asked: String, hits: Vec<SearchHit>) {
    let Some(ui) = weak.upgrade() else { return };
    if !ui.global::<Shell>().get_palette_open()
        || ui.global::<Shell>().get_palette_query().trim() != asked
    {
        return;
    }
    PALETTE.with(|cell| cell.borrow_mut().hits = hits);
    fill_palette(&ui, &asked);
}

/// The tray menu is a Windows menu, so it takes the app's choice (1 like Windows, 2 dark, 3 light), as Media's does.
fn sync_menu_theme(mode: ThemeMode) {
    rimelight_platform::set_menu_theme(match mode {
        ThemeMode::System => 1,
        ThemeMode::Dark => 2,
        ThemeMode::Light => 3,
    });
}

/// The theme switch cycles system, light, dark. The mode is applied at once; no restart and no toast.
fn wire_theme(ui: &AppWindow, mode: Rc<Cell<ThemeMode>>) {
    let weak = ui.as_weak();
    ui.global::<WindowCtl>().on_theme_clicked(move || {
        let Some(ui) = weak.upgrade() else { return };
        let next = next_mode(mode.get());
        mode.set(next);
        slint_theme::set_mode(&ui, next.into());
        sync_menu_theme(next);
    });
}

/// Draws the quick action menu again, and its item count. Called at start and when the project list loads, since New issue
/// is disabled while the person may create issues in no project.
fn refresh_quick_categories(ui: &AppWindow) {
    let categories = quick_categories(!projects::editable().is_empty());
    let item_count: usize = categories.iter().map(|c| c.items.row_count()).sum();
    // The tray's Actions submenu is the same list, so it follows the quick action menu.
    let actions = tray_actions(&categories);
    TRAY.with(|t| {
        if let Some(tray) = t.borrow().as_ref() {
            tray.set_tray_actions(actions);
        }
    });
    ui.global::<Shell>().set_quick_item_count(item_count as i32);
    ui.global::<Shell>()
        .set_quick_categories(ModelRc::new(VecModel::from(categories)));
}

/// The tray's Actions submenu: every quick action menu item, in the menu's order.
fn tray_actions(categories: &[QuickCategory]) -> ModelRc<TrayAction> {
    let rows: Vec<TrayAction> = categories
        .iter()
        .flat_map(|category| category.items.iter())
        .map(|item| TrayAction {
            id: item.id,
            title: item.label,
            enabled: item.enabled,
        })
        .collect();
    ModelRc::new(VecModel::from(rows))
}

/// The quick action menu (IA section 4): one section per `space_nav::quick` category, Personal first, then Chat. The
/// categories and their item ids and labels come from that model; this function only adds the icon for each item. New
/// issue is disabled (with a hint) unless `can_new_issue` says the person may create issues in some project.
fn quick_categories(can_new_issue: bool) -> Vec<QuickCategory> {
    space_nav::quick::categories()
        .iter()
        .map(|category| {
            let items: Vec<QuickItem> = category
                .items
                .iter()
                .map(|item| {
                    let enabled = item.id != "new_issue" || can_new_issue;
                    QuickItem {
                        id: item.id.into(),
                        label: item.label.into(),
                        icon: quick_icon(item.id).into(),
                        enabled,
                        hint: if enabled {
                            "".into()
                        } else {
                            "Only a member of a project can create issues in it.".into()
                        },
                    }
                })
                .collect();
            QuickCategory {
                title: category.title.into(),
                items: ModelRc::new(VecModel::from(items)),
            }
        })
        .collect()
}

/// The Lucide icon name of a quick action item id (`space_nav::quick`). The icon is a UI choice, so it lives here.
fn quick_icon(id: &str) -> &'static str {
    match id {
        "new_mail" => "mail",
        "new_event" => "calendar-plus",
        "new_task" => "square-check",
        "new_note" => "notebook-pen",
        "new_canvas" => "presentation",
        "new_asset" => "folder-open",
        "new_channel" => "hash",
        "new_chat" => "message-square",
        "new_room" => "users-round",
        "new_group" => "users",
        "new_issue" => "circle-dot",
        "focus" => "timer",
        _ => "plus",
    }
}

/// The quick action pick: records the item id (`space_nav::quick`). The menu closes in the markup. New issue opens its
/// dialog (src/pages/projects/new_issue.rs); the other items have no dialog yet, so nothing else happens.
fn wire_quick_action(ui: &AppWindow, canvas: CanvasList<AppWindow>) -> Rc<RefCell<Option<String>>> {
    let last = Rc::new(RefCell::new(None));
    std::mem::forget(super::focus::Focus::new(ui));
    let record = last.clone();
    let weak = ui.as_weak();
    ui.global::<Shell>().on_quick_item_picked(move |id| {
        if id == "new_issue"
            && let Some(ui) = weak.upgrade()
        {
            ui.invoke_new_issue_requested();
        }
        // "New Canvas" creates a canvas in the personal space and opens it, as the Canvas page's create does.
        if id == "new_canvas" {
            canvas.create_personal();
        }
        // "New Email" goes to /mail and opens a blank compose once. The Mail page waits for a session when there is none.
        if id == "new_mail"
            && let Some(ui) = weak.upgrade()
        {
            ui.invoke_navigate_requested("/mail".into());
            space_area_home::mail::compose_new_requested();
        }
        // "New Note" shows the Notebook page on its Notes tab with the quick-create form open, as Personal's "note" does.
        if id == "new_note"
            && let Some(ui) = weak.upgrade()
        {
            ui.invoke_navigate_requested("/home/notebook".into());
            notebook_quick_note();
        }
        // "New Asset" queues the picked files into the personal drive, then shows Assets (Home > Personal).
        if id == "new_asset" {
            drive_page::new_asset_picked();
            if let Some(ui) = weak.upgrade() {
                ui.invoke_navigate_requested("/home/assets".into());
            }
        }
        // "New Task" opens the quick to-do modal (the Tasks page's quick create, app_shell tail).
        if id == "new_task" {
            tasks_quick_open();
        }
        if id == "focus"
            && let Some(ui) = weak.upgrade()
        {
            ui.global::<space_ui_slint::FocusState>().set_open(true);
        }
        *record.borrow_mut() = Some(id.to_string());
    });
    // The page's primary action (OQ21) opens the dialog of its id, as a quick action pick does.
    let weak = ui.as_weak();
    ui.global::<Shell>().on_primary_action_requested(move || {
        let Some(ui) = weak.upgrade() else { return };
        if let Some(id) = parse(ui.get_page_route().as_str()).and_then(|m| m.page.primary_action) {
            ui.global::<Shell>().invoke_quick_item_picked(id.into());
        }
    });
    last
}

/// The order of the theme button (SF.4, IA section 5): system, then light, then dark, then system again.
fn next_mode(mode: ThemeMode) -> ThemeMode {
    match mode {
        ThemeMode::System => ThemeMode::Light,
        ThemeMode::Light => ThemeMode::Dark,
        ThemeMode::Dark => ThemeMode::System,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_cycles_system_light_dark() {
        assert_eq!(next_mode(ThemeMode::System), ThemeMode::Light);
        assert_eq!(next_mode(ThemeMode::Light), ThemeMode::Dark);
        assert_eq!(next_mode(ThemeMode::Dark), ThemeMode::System);
    }

    #[test]
    fn every_area_with_pages_has_a_first_route() {
        for area in Area::ALL {
            let has_pages = sidebar_entries(area)
                .iter()
                .any(|entry| entry.route.is_some());
            assert_eq!(first_route(area).is_some(), has_pages, "{area:?}");
        }
    }
}

thread_local! {
    /// The Tasks page of the window (Home > Tasks, `/home/tasks`). `wire` sets it; the controller lives from one session start
    /// to the next sign-out.
    static TASKS: RefCell<Option<TasksSlot>> = const { RefCell::new(None) };
}

/// The Tasks page's window and data slot, and its controller while a session lasts.
struct TasksSlot {
    ui: slint::Weak<AppWindow>,
    data: DataCell,
    page: Option<space_ui_slint::tasks_glue::TodosPage>,
    /// The quick-create controller of the session (`New Task`).
    quick: Option<tasks_ui::QuickTodoController>,
}

/// A session began (sign-in or a user switch): the Tasks page starts a controller on the session's data and loads the list,
/// and the quick to-do modal is wired to the same API. Called by the session driver on the UI thread.
pub fn tasks_session_started() {
    TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        let Some(slot) = tasks.as_mut() else {
            return;
        };
        // The previous session's controllers go first, so their late replies are not shown.
        slot.page = None;
        slot.quick = None;
        let Some(ui) = slot.ui.upgrade() else {
            return;
        };
        let Some(source) = slot.data.borrow().clone() else {
            return;
        };
        let api = tasks_ui::api(space_area_home::tasks::transport(source, slot.ui.clone()));
        let page = space_ui_slint::tasks_glue::TodosPage::new(&ui, api.clone());
        page.activate();
        slot.page = Some(page);
        slot.quick = Some(quick_todo_for(&ui, api));
    });
}

/// The quick-create controller over `api`. Its state drives the window's quick to-do modal, and a saved to-do reloads the
/// Tasks page when it is open. Its window callbacks are wired here, as the page's are.
fn quick_todo_for(
    ui: &AppWindow,
    api: Arc<dyn tasks_ui::TodoApi>,
) -> tasks_ui::QuickTodoController {
    let weak = ui.as_weak();
    let seen_saved = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let quick = tasks_ui::QuickTodoController::new(api, move |view: tasks_ui::QuickTodoView| {
        let saved =
            seen_saved.swap(view.saved_seq, std::sync::atomic::Ordering::SeqCst) != view.saved_seq;
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_quick_todo_open(view.open);
            ui.set_quick_todo_busy(view.busy);
            ui.set_quick_todo_error(view.error.clone().unwrap_or_default().into());
            if saved && ui.get_page_route().as_str() == "/home/tasks" {
                ui.global::<space_ui_slint::TodosState>()
                    .invoke_refresh_requested();
            }
        });
    });
    let q = quick.clone();
    ui.on_quick_todo_save(move |title, category, priority, due, recurring, interval| {
        q.save(&title, &category, &priority, &due, recurring, &interval);
    });
    let q = quick.clone();
    ui.on_quick_todo_cancel(move || q.close());
    // The Tasks page's "New Task" button opens the same quick modal as the quick action.
    let q = quick.clone();
    ui.global::<space_ui_slint::TodosState>()
        .on_new_task_requested(move || q.open());
    quick
}

/// The session ended (sign-out): the Tasks page and the quick modal drop their controllers, and the window is cleared, so one
/// person's tasks never show for another. Called by the session driver on the UI thread.
pub fn tasks_session_ended() {
    TASKS.with(|tasks| {
        let mut tasks = tasks.borrow_mut();
        let Some(slot) = tasks.as_mut() else {
            return;
        };
        slot.page = None;
        slot.quick = None;
        if let Some(ui) = slot.ui.upgrade() {
            ui.set_quick_todo_open(false);
            space_ui_slint::tasks_glue::show_view(&ui, &tasks_ui::TodosView::default());
        }
    });
}

/// "New Task" (the quick action): opens the quick to-do modal when a session is open. Called on the UI thread.
pub fn tasks_quick_open() {
    TASKS.with(|tasks| {
        let quick = tasks.borrow().as_ref().and_then(|slot| slot.quick.clone());
        if let Some(quick) = quick {
            quick.open();
        }
    });
}

thread_local! {
    /// The Notebook pages of the window (Home > Notebook, `/home/notebook`). `wire` sets the slot; the page controllers live
    /// from one session start to the next sign-out.
    static NOTEBOOK: RefCell<Option<NotebookSlot>> = const { RefCell::new(None) };
}

/// The Notebook pages' window and data slot, and their controllers while a session lasts.
struct NotebookSlot {
    ui: slint::Weak<AppWindow>,
    data: DataCell,
    notes: Option<space_ui_slint::notes_glue::NotesPage>,
    notebooks: Option<space_ui_slint::notebooks_glue::NotebooksPage>,
}

/// A session began (sign-in or a user switch): the Notes and Notebooks pages start controllers on the session's data and
/// load their lists. Called by the session driver on the UI thread.
pub fn notebook_session_started() {
    NOTEBOOK.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(slot) = slot.as_mut() else {
            return;
        };
        // The previous session's controllers go first, so their late replies are not shown.
        slot.notes = None;
        slot.notebooks = None;
        let Some(ui) = slot.ui.upgrade() else {
            return;
        };
        let Some(source) = slot.data.borrow().clone() else {
            return;
        };
        let transport = space_area_home::notebook::transport(source, slot.ui.clone());
        let notes = space_ui_slint::notes_glue::NotesPage::new(
            &ui,
            notebook_ui::notes::api(transport.clone()),
        );
        let notebooks = space_ui_slint::notebooks_glue::NotebooksPage::new(
            &ui,
            notebook_ui::notebooks::api(transport),
        );
        slot.notes = Some(notes);
        slot.notebooks = Some(notebooks);
    });
    // The lists load with the session. A deep link the window already shows (/home/notebook/:id at start-up) opens its note.
    let Some(ui) = NOTEBOOK.with(|slot| slot.borrow().as_ref().and_then(|slot| slot.ui.upgrade()))
    else {
        return;
    };
    let route = ui.get_page_route().to_string();
    let note = parse(&route)
        .filter(|matched| matched.page.route.starts_with("/home/notebook"))
        .and_then(|matched| {
            matched
                .params
                .into_iter()
                .find(|(name, _)| name.as_str() == "id")
        })
        .map(|(_, id)| id);
    notebook_route_opened(note);
}

/// The session ended (sign-out): both pages drop their controllers and show empty views, so one person's notes never show
/// for another. Called by the session driver on the UI thread.
pub fn notebook_session_ended() {
    NOTEBOOK.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(slot) = slot.as_mut() else {
            return;
        };
        slot.notes = None;
        slot.notebooks = None;
        if let Some(ui) = slot.ui.upgrade() {
            space_ui_slint::notes_glue::show_view(&ui, &notebook_ui::notes::NotesView::default());
            space_ui_slint::notebooks_glue::show_view(
                &ui,
                &notebook_ui::notebooks::NotebooksView::default(),
            );
        }
    });
}

/// The Notebook page opened: both lists are fetched again. A deep link (`note` is the `:id` of `/home/notebook/:id`) opens
/// that note on the Notes tab, once its list has loaded.
fn notebook_route_opened(note: Option<String>) {
    NOTEBOOK.with(|slot| {
        let slot = slot.borrow();
        let Some(slot) = slot.as_ref() else {
            return;
        };
        let (Some(notes), Some(notebooks)) = (slot.notes.as_ref(), slot.notebooks.as_ref()) else {
            return;
        };
        notebooks.activate();
        notes.activate();
        if let Some(id) = note {
            if let Some(ui) = slot.ui.upgrade() {
                ui.global::<space_ui_slint::NotebookRouteState>()
                    .set_tab("notes".into());
            }
            notes.controller().open_when_loaded(&id);
        }
    });
}

/// "New Note" (the quick action): the Notes tab's quick-create form opens when a session is open. Called on the UI thread.
pub fn notebook_quick_note() {
    NOTEBOOK.with(|slot| {
        let slot = slot.borrow();
        let Some(slot) = slot.as_ref() else {
            return;
        };
        let (Some(ui), Some(notes)) = (slot.ui.upgrade(), slot.notes.as_ref()) else {
            return;
        };
        ui.global::<space_ui_slint::NotebookRouteState>()
            .set_tab("notes".into());
        notes.open_quick();
    });
}

/// Whether `route` is a Notebook page route (`/home/notebook` or `/home/notebook/:id`).
fn is_notebook_route(route: &str) -> bool {
    parse(route).is_some_and(|matched| matched.page.route.starts_with("/home/notebook"))
}
