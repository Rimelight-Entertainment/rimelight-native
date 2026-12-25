//! The Content area's window glue (CMS.6): `wire_content!` expanded for the generated window, the block editor's binder for
//! the page, and the route dispatch the shell calls when a content page reports `content-opened`.
//!
//! The content pages are one set of globals per window. A page is wired for its route when it opens (the wiring replaces the
//! callbacks of the one before). UNSURE: two tile groups that both show content pages share the globals, as the other areas
//! do; the newer route's state wins.

use std::cell::RefCell;
use std::rc::Rc;

use rimelight_editor::{EditorController, HostEvent, RemoteCursor};
use space_area_content::home::HomeWindow;
use space_area_content::page::PageWindow;
use space_area_content::page::{self, EditorBinder, EditorHandle, PageDeps, Target};
use space_area_content::presence;
use space_area_content::routes::{self, Route};
use space_area_content::scope::{Scope, ScopeReady, ready_scope};
use space_area_content::{
    collections, game, game_releases, game_shared, game_suggestions, home, review,
};
use space_page_kit::load::LoadState;
use space_page_kit::page_data::DataCell;
use space_page_kit::projects;

use crate::slint_ui::block_editor::{BlockEditorBinding, bind_block_editor};
use crate::slint_ui::webviews::WebHost;
use crate::slint_ui::{AppWindow, Shell};
use slint::ComponentHandle as _;

// wire_content! is expanded in space_ui_slint, where AppWindow is generated (orphan rule), as the other areas do.

/// The editor binding over the window's `EditorBridge`. The page's controller and host callback bind each time a page opens:
/// one editor is live per window, and the newest binding takes over its callbacks (the editor's README).
struct Bound(Rc<BlockEditorBinding>);

impl EditorHandle for Bound {
    fn refresh(&self) {
        self.0.refresh();
    }

    fn set_remote_cursors(&self, cursors: Vec<RemoteCursor>) {
        self.0.set_remote_cursors(cursors);
    }
}

/// The handle when the window is gone: the page keeps its state, and nothing is drawn.
struct Detached;

impl EditorHandle for Detached {
    fn refresh(&self) {}

    fn set_remote_cursors(&self, _cursors: Vec<RemoteCursor>) {}
}

/// The editor binder of the content page: binds the controller to the window's editor.
fn editor_binder(window: slint::Weak<AppWindow>) -> EditorBinder {
    Box::new(
        move |controller: Rc<RefCell<EditorController>>,
              on_host: Box<dyn Fn(HostEvent)>|
              -> Rc<dyn EditorHandle> {
            match window.upgrade() {
                Some(ui) => Rc::new(Bound(bind_block_editor(&ui, controller, on_host))),
                None => Rc::new(Detached),
            }
        },
    )
}

/// The content page kind of a route, for the shell's `content-kind` callback: "home", "page", "page-types",
/// "reviews", "game", "game-releases", "game-suggestions",
/// "game-shared", or "" when the route is not a content page.
pub fn kind(route: &str) -> &'static str {
    match routes::parse(route) {
        Some(Route::ScopeHome(..)) => "home",
        Some(Route::Page { .. } | Route::GamePage { .. }) => "page",
        Some(Route::PageTypes) => "page-types",
        Some(Route::Reviews) => "reviews",
        Some(Route::Game(_)) => "game",
        Some(Route::GameReleases) => "game-releases",
        Some(Route::GameSuggestions) => "game-suggestions",
        Some(Route::GameShared) => "game-shared",
        None => "",
    }
}

/// What the content pages need from the shell: the page data slot and the web views of the editor's web-only blocks.
pub struct Context {
    pub data: DataCell,
    pub web: Rc<RefCell<WebHost>>,
}

/// The scopes the reviews page searches: Company, then each project the person is in.
fn review_scopes() -> Vec<(Scope, String)> {
    let mut scopes = vec![(Scope::Company, "Company".to_string())];
    for project in projects::list() {
        scopes.push((
            Scope::Project {
                key: project.key,
                id: project.id,
            },
            format!("Project: {}", project.name),
        ));
    }
    scopes
}

thread_local! {
    /// The content route that waits for the project list, with the context to open it with (see [`projects_loaded`]).
    static WAITING: RefCell<Option<(String, Rc<Context>)>> = const { RefCell::new(None) };
}

/// Resolves a route's project for opening. `None` means the page does not open now: it shows the loading state while the
/// project list loads (and opens when it arrives, see [`projects_loaded`]), the list's error with a retry when the list
/// request failed (see [`projects_failed`]), or "Project not found" once the list has loaded.
fn gate(ui: &AppWindow, cx: &Context, route: &str, scope: Scope) -> Option<Scope> {
    let load_error = projects::load_error();
    match ready_scope(
        scope,
        projects::is_loaded(),
        load_error.as_deref(),
        &projects::list(),
    ) {
        ScopeReady::Open(scope) => Some(scope),
        ScopeReady::Wait => {
            remember_waiting(cx, route);
            set_scope_state(ui, route, LoadState::Loading, None);
            None
        }
        ScopeReady::Failed(message) => {
            remember_waiting(cx, route);
            show_load_error(ui, route, &message);
            None
        }
        ScopeReady::NotFound => {
            set_scope_state(ui, route, LoadState::Error, Some("Project not found"));
            None
        }
    }
}

/// Keeps the route to open when the project list arrives.
fn remember_waiting(cx: &Context, route: &str) {
    let waiting = Rc::new(Context {
        data: cx.data.clone(),
        web: cx.web.clone(),
    });
    WAITING.with(|w| *w.borrow_mut() = Some((route.to_string(), waiting)));
}

/// Shows the error state of a content page with `message`, and a retry that asks for the project list again.
fn show_load_error(ui: &AppWindow, route: &str, message: &str) {
    let weak = ui.as_weak();
    let retry = move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_projects_refresh();
        }
    };
    match routes::parse(route) {
        Some(Route::ScopeHome(..)) => {
            HomeWindow::show_state(ui, LoadState::Error);
            HomeWindow::show_error(ui, message);
            HomeWindow::on_retry(ui, retry);
        }
        Some(Route::Page { .. }) => {
            PageWindow::show_state(ui, LoadState::Error);
            PageWindow::show_error(ui, message);
            PageWindow::on_retry(ui, retry);
        }
        _ => {}
    }
}

/// The project list request failed: a content route waiting for it shows the error, with a retry (see [`show_load_error`]).
/// The route stays waiting, so a retry that loads the list opens it.
pub fn projects_failed(ui: &AppWindow, message: &str) {
    let Some(route) = WAITING.with(|w| w.borrow().as_ref().map(|(route, _)| route.clone())) else {
        return;
    };
    if ui.get_page_route().as_str() == route {
        show_load_error(ui, &route, message);
    }
}

/// Shows a load state (and an optional notice) on the content page the route names.
fn set_scope_state(ui: &AppWindow, route: &str, state: LoadState, notice: Option<&str>) {
    match routes::parse(route) {
        Some(Route::ScopeHome(..)) => {
            HomeWindow::show_state(ui, state);
            if let Some(text) = notice {
                HomeWindow::show_notice(ui, text);
            }
        }
        Some(Route::Page { .. }) => {
            PageWindow::show_state(ui, state);
            if let Some(text) = notice {
                PageWindow::show_notice(ui, text);
            }
        }
        _ => {}
    }
}

/// The project list has loaded: opens the content route that was waiting for it, if the window still shows that route.
pub fn projects_loaded(ui: &AppWindow) {
    let Some((route, cx)) = WAITING.with(|w| w.borrow_mut().take()) else {
        return;
    };
    if ui.get_page_route().as_str() == route {
        open(ui, &cx, &route);
    }
}

/// What a page needs from this window.
fn page_deps(ui: &AppWindow, cx: &Context) -> PageDeps {
    let web = cx.web.clone();
    PageDeps {
        binder: editor_binder(ui.as_weak()),
        on_web: Box::new(move |event| web.borrow_mut().on_editor_event(event)),
        name: ui.global::<Shell>().get_user_name().to_string(),
        // The caller's stable presence colour: the hash of their user id (`presence::colour_for`).
        color: presence::colour_hex(ui.get_user_id().as_str()),
    }
}

/// Wires the content page the route names onto the window, and loads it. The shell calls it when a content page reports
/// `content-opened`. Routes that are not content pages do nothing.
pub fn open(ui: &AppWindow, cx: &Context, route: &str) {
    WAITING.with(|w| w.borrow_mut().take());
    let Some(parsed) = routes::parse(route) else {
        return;
    };
    match parsed {
        Route::ScopeHome(scope, collection) => {
            let Some(scope) = gate(ui, cx, route, scope) else {
                return;
            };
            let view = home::wire(ui, cx.data.clone(), scope, collection);
            // The move dialog's projects and the teams and departments come from the home's own load.
            view.set_projects(projects::list());
            view.load();
        }
        Route::Page {
            scope,
            collection,
            page: page_id,
            edit,
        } => {
            let Some(scope) = gate(ui, cx, route, scope) else {
                return;
            };
            let target = Target::Page(collection);
            let deps = page_deps(ui, cx);
            page::wire(ui, cx.data.clone(), scope, target, &page_id, edit, deps).load();
        }
        Route::GamePage { key, page: id } => {
            let scope = Scope::Project {
                key,
                id: String::new(),
            };
            let (target, page_id) = (Target::Game(id), id.to_string());
            let deps = page_deps(ui, cx);
            page::wire(ui, cx.data.clone(), scope, target, &page_id, true, deps).load();
        }
        Route::PageTypes => collections::wire(ui, cx.data.clone()).load(),
        Route::Game(key) => game::wire(ui, cx.data.clone(), key).load(),
        Route::GameReleases => game_releases::wire(ui, cx.data.clone()).load(),
        Route::GameSuggestions => game_suggestions::wire(ui, cx.data.clone()).load(),
        Route::GameShared => game_shared::wire(ui, cx.data.clone()).load(),
        Route::Reviews => {
            let view = review::wire_reviews(ui, cx.data.clone());
            view.set_scopes(review_scopes());
            view.load();
        }
    }
}
