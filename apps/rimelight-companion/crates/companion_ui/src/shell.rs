//! The app shell's Rust side, on the shared shell models of `rimelight_shell` (the same ones Rimelight Space and Personal use): the
//! tabs, the back and forward history, the tile groups, the workspaces and their saving. It fills the rail (Home and the Tales), the
//! side bar, the tab menus and the command palette (Ctrl+K), and it keeps the player's settings.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use companion_core::Language;
use companion_core::nav::{Area, Route, selected_row, side_bar};
use companion_core::store::{SERVER, SERVER_ENV, Settings, Store as ContentStore};
use rimelight_shell::desk::{PageHeader, SAVE_DELAY};
use rimelight_shell::routes::Routes;
use rimelight_shell::tabs::action;
use rimelight_shell::workspace::{FileStore, MemoryStore, Store, app_data_folder, startup};
use rimelight_ui_kit::theme::Mode;
use rimelight_ui_kit::toast::{Toast, Tone};
use shell_glue::{TabHost, Tabs, Toasts, menu_items, start_clock, wire_tabs, wire_window_keys};
use slint::{
    CloseRequestResponse, ComponentHandle as _, ModelRc, SharedString, Timer, TimerMode, VecModel,
};

use crate::generated::{
    AppWindow, CommandItem, Companion, Icons, Overlays, RailItem, SettingsState, Shell,
    SidebarItem, SidebarItemKind, WindowCtl,
};
use crate::{decks, guides, online, overlay, pages, theme};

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

/// What a tile group's header shows for the page at `route`.
fn header_of(route: &str) -> PageHeader {
    PageHeader {
        icon: icon_of(route).to_owned(),
        title: title_of(route).unwrap_or_default(),
        crumbs: crumbs_of(route)
            .into_iter()
            .map(|(label, _)| label)
            .collect(),
        can_share: !route.is_empty(),
        inspector: false,
    }
}

rimelight_shell::shell_glue!(crate::generated, CompanionRoutes);

/// The window with its tabs. The clock stops when its timer is dropped, so it lives here.
pub struct AppShell {
    ui: AppWindow,
    tabs: Rc<Tabs>,
    toasts: Rc<Toasts>,
    _clock: Timer,
}

impl AppShell {
    /// Opens `route` in the focused tab: the route is pushed onto that tab's history, and the page's data loads.
    pub fn navigate(&self, route: &str) {
        let Some(title) = title_of(route) else {
            return;
        };
        self.tabs.navigate(route, &title);
        self.show_active();
    }
}

impl TabHost for AppShell {
    fn tabs(&self) -> &Tabs {
        &self.tabs
    }

    fn show_active(&self) {
        match self.tabs.active_route() {
            Some(route) => show_route(&self.ui, &route),
            None => self.ui.set_route("".into()),
        }
        self.tabs.sync();
    }

    fn open_new_tab(&self, route: &str) {
        let Some(title) = title_of(route) else {
            return;
        };
        self.tabs.open_new_tab(route, &title);
        self.show_active();
    }

    /// The player's own decks are only on this computer, so one is copied as its code. A shared one has its page on the website.
    fn copy_link(&self, route: &str) {
        match Route::parse(route) {
            Some(Route::Deck(_)) => return decks::copy_code(&self.ui, route),
            Some(Route::Build(address) | Route::Guide(_, address)) => {
                return online::copy_link(&self.ui, &address);
            }
            _ => {}
        }
        self.ui.invoke_copy_text(link_for(route).into());
        self.toasts.show(Toast::new(
            Tone::Success,
            pages::language().pick("Link copied", "Link copiado"),
            "Close",
        ));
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
    ui.global::<Shell>()
        .set_tab_items(ModelRc::new(VecModel::from(tabs)));
    ui.global::<Shell>()
        .set_more_areas(ModelRc::new(VecModel::from(more.to_vec())));
    ui.global::<Shell>()
        .set_rail_items(ModelRc::new(VecModel::from(areas.to_vec())));
}

/// Shows `route` in the window: its title, the area that owns it on the rail, and that area's side bar with the row of the route
/// highlighted. A page whose area isn't known yet (the content isn't here) keeps the area that is shown.
fn show_route(ui: &AppWindow, route: &str) {
    let Some(route) = Route::parse(route) else {
        return;
    };
    let shown = usize::try_from(ui.global::<Shell>().get_shell_area()).unwrap_or(0);
    let (area, selected) = pages::with_library(|library, language| {
        ui.set_route(route.path().into());
        ui.set_page_title(pages::title(&route).into());
        let area = route.area(library);
        let area = area.unwrap_or(*Area::ALL.get(shown).unwrap_or(&Area::Home));
        let rows = side_bar(area, language);
        ui.global::<Shell>()
            .set_sidebar_title(area.title(language).into());
        ui.global::<Shell>().set_sidebar_icon(area.icon().into());
        let selected = selected_row(&rows, &route, library);
        let rows = rows.into_iter().map(|row| SidebarItem {
            label: row.label.into(),
            icon: row.icon.into(),
            kind: SidebarItemKind::Page,
            ..Default::default()
        });
        ui.global::<Shell>()
            .set_sidebar_rows(ModelRc::new(VecModel::from(rows.collect::<Vec<_>>())));
        (area, selected)
    });
    let index = Area::ALL.iter().position(|a| *a == area).unwrap_or(0);
    ui.global::<Shell>().set_shell_area(index as i32);
    ui.global::<Shell>()
        .set_tab_selected(if index < PHONE_TABS { index as i32 } else { -1 });
    ui.global::<Shell>()
        .set_sidebar_selected(selected.map_or(-1, |row| row as i32));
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
    ui.global::<Shell>()
        .set_palette_rows(ModelRc::new(VecModel::from(rows)));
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
    theme::app::install_ui_strings(ui, portuguese);
    ui.global::<WindowCtl>()
        .set_language_index(i32::from(portuguese));
    ui.global::<SettingsState>()
        .set_language(language.code().into());
    pages::set_language(ui, language);
    fill_rail(ui);
}

/// The status bar clock: local time as HH:MM (24 hours).
/// The order of the theme button (SF.4, IA section 5): system, then light, then dark, then system again.
fn next_mode(mode: Mode) -> Mode {
    match mode {
        Mode::System => Mode::Light,
        Mode::Light => Mode::Dark,
        Mode::Dark => Mode::System,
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

/// Sets the theme: the window's colours, and the choice in the settings.
fn apply_theme(ui: &AppWindow, mode: Mode) {
    theme::app::set_mode(ui, mode);
    overlay::set_theme(mode);
    sync_menu_theme(mode);
    ui.global::<SettingsState>()
        .set_theme(mode_name(mode).into());
}

fn apply_zoom(ui: &AppWindow, percent: f32) {
    ui.global::<Shell>().set_zoom_percent(percent);
    ui.global::<Shell>().set_zoom_applied(percent);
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
    ui.global::<Shell>().set_mac_keys(cfg!(target_os = "macos"));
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
    ui.global::<SettingsState>().set_notices(settings.notices);
    apply_language(&ui, Language::from_code(&settings.language));

    let toasts = Toasts::start(&ui);
    let clock = start_clock(&ui);
    let store: Rc<dyn Store> = match FileStore::in_app_data(APP_FOLDER) {
        Some(store) => Rc::new(store),
        None => Rc::new(MemoryStore::default()),
    };
    let (workspaces, saver, loaded) = startup::<CompanionRoutes>(store);
    let tabs = Tabs::new(&ui, workspaces, saver, header_of);
    ui.global::<Shell>()
        .set_share_items(menu_items(&[action("copy_link", "Copy link", true)]));
    let shell = Rc::new(AppShell {
        ui: ui.clone_strong(),
        tabs: tabs.clone(),
        toasts,
        _clock: clock,
    });
    // The utility language (`Ui`, `Router`), once per window. A Router link opens in the focused tab.
    let weak_shell = Rc::downgrade(&shell);
    theme::app::install_ui(&ui, move |href| {
        if let Some(shell) = weak_shell.upgrade() {
            shell.navigate(href);
        }
    });
    wire_settings(&ui, &shell, &prefs, &mode);
    // The window draws its own frame: the title bar moves, minimises, maximises and closes it.
    rimelight_platform::wire_frame!(ui, WindowCtl);
    wire_navigation(&ui, &shell);
    wire_tabs(&ui, &shell);
    wire_palette(&ui, &shell);
    wire_window_keys(&ui, crate::keymap::WINDOW_SCOPE, |_| false);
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
        ui.global::<Shell>().on_quit_clicked(move || {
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
    let retitle = || {
        let shell = weak_shell.clone();
        move || {
            if let Some(shell) = shell.upgrade() {
                shell.tabs.retitle();
                shell.show_active();
            }
        }
    };
    decks::start(&ui, &folder, retitle());
    guides::start(&ui, &folder, retitle());
    online::start(&ui, &server, &folder, retitle());
    overlay::start(&ui, settings.lookup);
    online::set_notices(settings.notices);
    pages::start(&ui, ContentStore::new(&folder, &server), retitle());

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
fn wire_settings(ui: &AppWindow, shell: &Rc<AppShell>, prefs: &Rc<Prefs>, mode: &Rc<Cell<Mode>>) {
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
        ui.global::<WindowCtl>()
            .on_theme_clicked(move || set(next_mode(mode.get())));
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
        ui.global::<Shell>()
            .on_zoom_changed(move |percent| set(percent));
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
        ui.global::<WindowCtl>().on_language_picked(move |index| {
            set(match index {
                1 => Language::Portuguese,
                _ => Language::English,
            });
        });
    }
    {
        let (weak, prefs) = (ui.as_weak(), prefs.clone());
        state.on_notices_picked(move |on| {
            if let Some(ui) = weak.upgrade() {
                ui.global::<SettingsState>().set_notices(on);
            }
            online::set_notices(on);
            prefs.change(|settings| settings.notices = on);
        });
    }
    {
        let (weak, prefs) = (ui.as_weak(), prefs.clone());
        ui.global::<Overlays>().on_turn_lookup(move |on| {
            if let Some(ui) = weak.upgrade() {
                overlay::turn(&ui, on);
            }
            prefs.change(|settings| settings.lookup = on);
        });
    }
    state.on_language_picked(move |code| set_language(Language::from_code(&code)));
}

/// The rail, the side bar, the breadcrumbs, the phone's tabs, and the links in the pages.
fn wire_navigation(ui: &AppWindow, shell: &Rc<AppShell>) {
    fn area_at(index: i32) -> Option<Area> {
        Area::ALL.get(usize::try_from(index).ok()?).copied()
    }
    /// The route of row `index` of the side bar that is shown.
    fn row_at(ui: &AppWindow, index: i32) -> Option<String> {
        let rows = side_bar(
            area_at(ui.global::<Shell>().get_shell_area())?,
            pages::language(),
        );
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
        ui.global::<Shell>()
            .on_rail_activated(move |index| open(index));
    }
    {
        let open = open_area.clone();
        ui.global::<Shell>()
            .on_more_area_activated(move |index| open(index + PHONE_TABS as i32));
    }
    let weak = ui.as_weak();
    ui.global::<Shell>().on_tab_activated(move |index| {
        if index < PHONE_TABS as i32 {
            open_area(index);
        } else if let Some(ui) = weak.upgrade() {
            ui.global::<Shell>().set_more_view(true);
            ui.global::<Shell>().set_drawer_open(true);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.global::<Shell>().on_sidebar_activated(move |index| {
        if let Some(shell) = weak.upgrade()
            && let Some(route) = row_at(&shell.ui, index)
        {
            shell.navigate(&route);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.global::<Shell>()
        .on_sidebar_opened_in_new_tab(move |index| {
            if let Some(shell) = weak.upgrade()
                && let Some(route) = row_at(&shell.ui, index)
            {
                shell.open_new_tab(&route);
            }
        });
    let weak = Rc::downgrade(shell);
    ui.global::<Shell>().on_crumb_activated(move |index| {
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
            // A page of the database, or in a guide also a page of the app or a video.
            if address.starts_with("https://") {
                rimelight_platform::open_uri(&address);
            } else if address.starts_with('/') {
                shell.navigate(&address);
            } else {
                shell.navigate(&Route::Page(address.to_string()).path());
            }
        }
    });
    // Android's Back, after the overlays: the focused tab steps back. False when it can't, so the system goes on.
    let weak = Rc::downgrade(shell);
    ui.global::<Shell>().on_system_back(move || {
        let Some(shell) = weak.upgrade() else {
            return false;
        };
        let can = shell.tabs.can_back();
        if can {
            shell.back();
        }
        can
    });
}

/// The command palette (Ctrl+K): the game's pages and the app's own.
fn wire_palette(ui: &AppWindow, shell: &Rc<AppShell>) {
    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_requested(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Shell>().set_palette_query("".into());
            fill_palette(&ui, "");
            ui.global::<Shell>().set_palette_open(true);
        }
    });
    let weak = ui.as_weak();
    ui.global::<Companion>().on_search(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Shell>().invoke_palette_requested();
        }
    });
    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_query_changed(move |query| {
        if let Some(ui) = weak.upgrade() {
            fill_palette(&ui, &query);
        }
    });
    let weak = Rc::downgrade(shell);
    ui.global::<Shell>().on_palette_picked(move |route| {
        // A pick on no row keeps the palette open.
        if let Some(shell) = weak.upgrade()
            && is_route(&route)
            && !route.is_empty()
        {
            shell.ui.global::<Shell>().set_palette_open(false);
            shell.navigate(&route);
        }
    });
    let weak = ui.as_weak();
    ui.global::<Shell>().on_palette_closed(move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<Shell>().set_palette_open(false);
        }
    });
}

/// Rebuilds the shortcuts dialog from the running keymap, at the start and after the player changes a shortcut.
pub fn refresh_shortcuts(ui: &AppWindow) {
    ui.global::<Shell>()
        .set_shortcut_sections(crate::keymap::shortcut_sections());
}

/// The About dialog, and the feedback and report forms, which open a GitHub issue in the browser.
fn wire_about(ui: &AppWindow, version: &str) {
    ui.global::<Shell>().set_about_version(version.into());
    ui.global::<Shell>().on_open_link(|url| {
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
    ui.global::<Shell>()
        .on_feedback_submitted(move |kind, message| {
            let Some(ui) = weak.upgrade() else { return };
            let title = format!("Companion feedback ({kind}): {message}");
            let (status, detail) = open_issue(&title, &message, "feedback");
            ui.global::<Shell>().set_feedback_status(status);
            ui.global::<Shell>().set_feedback_detail(detail);
        });
    let weak = ui.as_weak();
    ui.global::<Shell>()
        .on_report_submitted(move |title, description| {
            let Some(ui) = weak.upgrade() else { return };
            let (status, detail) = open_issue(&format!("Companion: {title}"), &description, "bug");
            ui.global::<Shell>().set_report_status(status);
            ui.global::<Shell>().set_report_detail(detail);
        });
}
