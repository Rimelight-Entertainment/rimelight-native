//! The scope home (CMS.6): one scope's pages in one collection, on one table. The toolbar holds the search box, the page type
//! filter (a MultiSelect over the collection's page types; none picked means all), the Status choice (Published: the pages in
//! the chosen state; Drafts: my drafts and the drafts I was invited to; In review: the drafts in review), the page state
//! segments (Active, Archived, Trashed; they apply to Published), and "New page". Each row's ⋯ menu is built by the window from
//! the row's flags, and its actions come back here.
//!
//! Routes: `/p/:key/{wiki,blog,docs,legal}`, `/company/{wiki,blog,docs,legal}`, `/company/teams/:id/wiki`, `/company/departments/:id/wiki`. The page loads on
//! the page data pattern (`space_page_kit::page_data`). Row actions that open a page navigate to its route; "Edit" navigates
//! with `?mode=edit`, and the page opens the caller's draft itself.
//!
//! This module is plain Rust. The window side is [`HomeWindow`]; `wire_content!` implements it for the generated window.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use slint::{ComponentHandle, Weak};
use space_client::content::{CreatePage, PageState, PageSummary, PageType, PatchPage, Visibility};
use space_client::error::ClientError;
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource};
use space_page_kit::projects::Project;

use crate::review::{self, DraftRow};
use crate::routes::{Collection, page_route};
use crate::scope::{
    Access, Scope, ScopeChoice, can_edit, can_manage, can_move, move_targets, parse_access,
    scope_choices,
};
use crate::view::{
    FALLBACK_LOCALE, PageRow, localized, matches_query, page_row, slug_from_title, type_name,
    type_passes, valid_slug,
};

/// What the Status choice lists: the pages, my drafts and invitations, or the drafts in review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListStatus {
    #[default]
    Published,
    Drafts,
    InReview,
}

impl ListStatus {
    /// The status of the Status choice's value ("published", "drafts" or "review"). Anything else is Published.
    pub fn from_value(value: &str) -> ListStatus {
        match value {
            "drafts" => ListStatus::Drafts,
            "review" => ListStatus::InReview,
            _ => ListStatus::Published,
        }
    }
}

/// The page state of a segment index: 0 Active, 1 Archived, 2 Trashed. Anything else is Active.
pub fn page_state_at(index: usize) -> PageState {
    match index {
        1 => PageState::Archived,
        2 => PageState::Trashed,
        _ => PageState::Active,
    }
}

/// The patch a row's state action sends: "archive", "unarchive", "trash" or "restore". `None` for any other action.
pub fn state_patch(action: &str) -> Option<PatchPage> {
    let mut patch = PatchPage::default();
    match action {
        "archive" => patch.is_archived = Some(true),
        "unarchive" => patch.is_archived = Some(false),
        "trash" => patch.is_trashed = Some(true),
        "restore" => patch.is_trashed = Some(false),
        _ => return None,
    }
    Some(patch)
}

/// One row of the table. The cells are in the table's column order (Title, Slug, Type, Status, Visibility, Updated,
/// Author) and then one empty cell for the Actions column. `id` is the page's id. The flags say what the row's ⋯ menu may do.
/// `indent`, `expandable` and `expanded` place the row in the tree view (0, false, false in the list view).
#[derive(Debug, Clone, PartialEq)]
pub struct ListEntry {
    pub id: String,
    pub cells: Vec<String>,
    pub public: bool,
    pub can_edit: bool,
    pub can_manage: bool,
    pub indent: i32,
    pub expandable: bool,
    pub expanded: bool,
    /// The page has a sibling above it (Move up) or below it (Move down).
    pub can_move_up: bool,
    pub can_move_down: bool,
}

/// One choice of the Type filter.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeChoice {
    pub value: String,
    pub label: String,
    /// The letter in the choice's badge (the first letter of its label).
    pub badge: String,
    pub checked: bool,
}

/// The window side of the scope home. `wire_content!` implements it for the generated window.
pub trait HomeWindow: ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_error(&self, text: &str);
    fn show_scope(&self, label: &str);
    /// The Type filter: the collection's page types with the picked ones checked, and the labels of the picked ones.
    fn show_type_filter(&self, choices: Vec<TypeChoice>, summary: &str);
    fn show_rows(&self, rows: Vec<ListEntry>);
    fn show_notice(&self, text: &str);
    /// The New page dialog: open or closed, its page type choices (slug, label) and its template choices (id, title).
    fn show_new_dialog(
        &self,
        open: bool,
        collections: Vec<(String, String)>,
        templates: Vec<(String, String)>,
        error: &str,
    );
    /// The move dialog: the targets (labels, in the order the picker gives) for the page with `page_id`.
    fn show_move_dialog(&self, page_id: &str, labels: Vec<String>);
    /// The tree view's toggle: `available` when the collection's pages form a tree (Wiki and Docs, Published, Active), and
    /// `tree` when the tree is the view now.
    fn show_view(&self, available: bool, tree: bool);
    /// The New page dialog's parent: the title of the page a new page goes under, or empty for a top-level page.
    fn show_new_parent(&self, label: &str);
    /// The Move under dialog for the page `page_id`: the choices as (page id, label). The first is the top level (empty id).
    fn show_move_under(&self, page_id: &str, choices: Vec<(String, String)>);
    /// The caller's user id, read on the UI thread (drafts and invitations are matched on it).
    fn user_id(&self) -> String;
    /// Opens a route in the shell (the app's `navigate` callback).
    fn navigate(&self, route: &str);
    /// Asks the window to reload the page (a Slint callback the page loads on). Used after a change, from a worker's result.
    fn ask_reload(&self);
    fn on_reload(&self, f: impl Fn() + 'static);
    fn on_retry(&self, f: impl Fn() + 'static);
    /// The Status choice's value ("published", "drafts" or "review").
    fn on_status(&self, f: impl Fn(String) + 'static);
    /// The page state segment's index (0 Active, 1 Archived, 2 Trashed).
    fn on_page_state(&self, f: impl Fn(i32) + 'static);
    /// A page type was picked or unpicked in the Type filter (its slug).
    fn on_type_toggled(&self, f: impl Fn(String) + 'static);
    fn on_search(&self, f: impl Fn(String) + 'static);
    fn on_new_open(&self, f: impl Fn() + 'static);
    /// The New page dialog's page type choice (its slug).
    fn on_new_collection(&self, f: impl Fn(String) + 'static);
    fn on_new_create(&self, f: impl Fn(String, String, String, String) + 'static);
    fn on_new_cancel(&self, f: impl Fn() + 'static);
    /// Answers the page's `row-index` lookup: the position of the row with an id, or -1.
    fn wire_row_index(&self);
    fn on_row_open(&self, f: impl Fn(String) + 'static);
    fn on_row_edit(&self, f: impl Fn(String) + 'static);
    fn on_row_move_open(&self, f: impl Fn(String) + 'static);
    fn on_row_move(&self, f: impl Fn(String, i32) + 'static);
    fn on_row_visibility(&self, f: impl Fn(String, bool) + 'static);
    /// The tree view's segment index (0 List, 1 Tree).
    fn on_view(&self, f: impl Fn(i32) + 'static);
    /// A row's chevron was clicked (the page id).
    fn on_row_expand(&self, f: impl Fn(String) + 'static);
    fn on_row_new_subpage(&self, f: impl Fn(String) + 'static);
    fn on_row_move_under_open(&self, f: impl Fn(String) + 'static);
    /// The page id and the new parent's id (empty for the top level).
    fn on_row_move_under(&self, f: impl Fn(String, String) + 'static);
    /// Moves a page up (-1) or down (+1) among its siblings.
    fn on_row_move_step(&self, f: impl Fn(String, i32) + 'static);
    /// A state action on a page: "archive", "unarchive", "trash" or "restore" (see [`state_patch`]).
    fn on_row_state(&self, f: impl Fn(String, String) + 'static);
    fn on_row_delete(&self, f: impl Fn(String) + 'static);
}

/// The request state of the scope home. Behind a `Mutex`, because a worker's result reads and writes it.
#[derive(Default)]
struct Shared {
    /// Bumped by every load. A load's result for an older number is dropped.
    generation: u64,
    /// The page types of the home's collection.
    page_types: Vec<PageType>,
    /// The pages in the chosen state (Published only).
    pages: Vec<PageSummary>,
    /// The drafts of the home's collection and scope (Drafts and In review only).
    drafts: Vec<DraftRow>,
    loaded: bool,
    error: Option<String>,
    status: ListStatus,
    /// The page state segment's index (see [`page_state_at`]). It applies to the published list.
    state_index: usize,
    /// The page type slugs picked in the Type filter. Empty means every type.
    types: Vec<String>,
    query: String,
    /// The projects the caller is in. Set by the app; the load adds the teams and departments.
    projects: Vec<Project>,
    /// The move targets, offered to every row's move dialog: Company, the projects, then the teams and departments the caller
    /// can see (built by `load` with [`scope_choices`]).
    scope_choices: Vec<ScopeChoice>,
    /// The home's team or department name, from the loaded lists (None while they load, and for other scopes).
    scope_name: Option<String>,
    /// The New page dialog.
    new_open: bool,
    /// The page type the dialog has picked (its templates are the ones shown).
    new_page_type: String,
    new_error: String,
    /// The page a new page goes under (set by "New subpage"); None for a top-level page.
    new_parent: Option<String>,
    /// The tree view is picked (it applies where the collection is a tree; see [`show`]).
    tree: bool,
    /// The pages whose children are hidden in the tree view.
    collapsed: HashSet<String>,
}

/// The scope home page: its state and the window it draws in. Built by [`wire`]. Clones share the state.
pub struct Home<W: HomeWindow> {
    ui: Weak<W>,
    data: DataCell,
    scope: Scope,
    /// The collection the home shows; its routes are built from it.
    route_collection: Collection,
    locale: String,
    shared: Arc<Mutex<Shared>>,
}

impl<W: HomeWindow> Clone for Home<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            scope: self.scope.clone(),
            route_collection: self.route_collection,
            locale: self.locale.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the scope home's callbacks on `ui` for `scope` and its `collection`. `data` is the slot the session driver fills;
/// until it is set, loads do nothing and the page stays in its loading state.
pub fn wire<W: HomeWindow>(
    ui: &W,
    data: DataCell,
    scope: Scope,
    collection: Collection,
) -> Home<W> {
    let home = Home {
        ui: ui.as_weak(),
        data,
        scope,
        route_collection: collection,
        locale: FALLBACK_LOCALE.to_string(),
        shared: Arc::new(Mutex::new(Shared::default())),
    };

    ui.wire_row_index();
    let page = home.clone();
    ui.on_reload(move || page.load());
    let page = home.clone();
    ui.on_retry(move || page.load());
    let page = home.clone();
    ui.on_status(move |value| page.set_status(&value));
    let page = home.clone();
    ui.on_page_state(move |index| page.set_page_state(index));
    let page = home.clone();
    ui.on_type_toggled(move |slug| page.toggle_type(&slug));
    let page = home.clone();
    ui.on_search(move |text| page.search(&text));
    let page = home.clone();
    ui.on_new_open(move || page.open_new());
    let page = home.clone();
    ui.on_new_collection(move |slug| page.pick_new_page_type(&slug));
    let page = home.clone();
    ui.on_new_create(move |collection, title, slug, template| {
        page.create(&collection, &title, &slug, &template)
    });
    let page = home.clone();
    ui.on_new_cancel(move || page.close_new());
    let page = home.clone();
    ui.on_row_open(move |id| page.open(&id, false));
    let page = home.clone();
    ui.on_row_edit(move |id| page.open(&id, true));
    let page = home.clone();
    ui.on_row_move_open(move |id| page.open_move(&id));
    let page = home.clone();
    ui.on_row_move(move |id, index| page.move_to(&id, index));
    let page = home.clone();
    ui.on_row_visibility(move |id, public| page.set_visibility(&id, public));
    let page = home.clone();
    ui.on_row_state(move |id, action| page.change_state(&id, &action));
    let page = home.clone();
    ui.on_row_delete(move |id| page.delete(&id));
    let page = home.clone();
    ui.on_view(move |index| page.set_view(index));
    let page = home.clone();
    ui.on_row_expand(move |id| page.toggle_expand(&id));
    let page = home.clone();
    ui.on_row_new_subpage(move |id| page.open_new_under(&id));
    let page = home.clone();
    ui.on_row_move_under_open(move |id| page.open_move_under(&id));
    let page = home.clone();
    ui.on_row_move_under(move |id, parent| page.move_under(&id, &parent));
    let page = home.clone();
    ui.on_row_move_step(move |id, direction| page.move_step(&id, direction));

    home
}

impl<W: HomeWindow> Home<W> {
    /// Sets the projects the move dialog offers. The app calls it before `load`.
    pub fn set_projects(&self, projects: Vec<Project>) {
        lock(&self.shared).projects = projects;
    }

    /// The generation of the latest load.
    pub fn generation(&self) -> u64 {
        lock(&self.shared).generation
    }

    /// Loads the collection's page types, then what the Status choice lists (the pages in the chosen state, or the drafts of
    /// this scope and collection), and the teams and departments the move dialog offers. Each load starts from the loading
    /// state.
    pub fn load(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (generation, status, state, me) = {
            let mut guard = lock(&self.shared);
            let s = &mut *guard;
            s.generation += 1;
            s.loaded = false;
            s.error = None;
            show(&ui, &self.scope, &self.locale, self.route_collection, s);
            (
                s.generation,
                s.status,
                page_state_at(s.state_index),
                ui.user_id(),
            )
        };
        let shared = self.shared.clone();
        let fetch_scope = self.scope.clone();
        let projects_list = lock(&self.shared).projects.clone();
        let collection = self.route_collection.slug();
        let (scope, locale) = (self.scope.clone(), self.locale.clone());
        let route_collection = self.route_collection;
        self.run(
            move |api, token| async move {
                let page_types = api.content_page_types(&token, collection).await?;
                let (pages, drafts) = match status {
                    ListStatus::Published => {
                        let pages = api
                            .content_pages(
                                &token,
                                &fetch_scope.to_page_scope(),
                                collection,
                                None,
                                Some(state),
                            )
                            .await?;
                        (pages, Vec::new())
                    }
                    ListStatus::Drafts | ListStatus::InReview => {
                        let drafts = review::gather_drafts(
                            &api,
                            &token,
                            &me,
                            FALLBACK_LOCALE,
                            &projects_list,
                        )
                        .await?
                        .into_iter()
                        .filter(|d| d.scope == fetch_scope && d.collection == collection)
                        .collect::<Vec<DraftRow>>();
                        (Vec::new(), drafts)
                    }
                };
                // UNSURE: a failed teams or departments list leaves those move targets out rather than failing the page.
                let teams = api.teams(&token).await.unwrap_or_default();
                let departments = api.departments(&token).await.unwrap_or_default();
                Ok((page_types, pages, drafts, teams, departments))
            },
            move |ui, result| {
                let mut guard = lock(&shared);
                let s = &mut *guard;
                if s.generation != generation {
                    return;
                }
                match result {
                    Ok((page_types, pages, drafts, teams, departments)) => {
                        let team_pairs: Vec<(String, String)> =
                            teams.into_iter().map(|t| (t.id, t.name)).collect();
                        let department_pairs: Vec<(String, String)> =
                            departments.into_iter().map(|d| (d.id, d.name)).collect();
                        s.scope_name = scope_name(&scope, &team_pairs, &department_pairs);
                        s.scope_choices =
                            scope_choices(&s.projects, &team_pairs, &department_pairs);
                        s.page_types = page_types;
                        s.pages = pages;
                        s.drafts = drafts;
                        s.loaded = true;
                    }
                    Err(e) => s.error = Some(space_page_kit::page_data::error_text(&e)),
                }
                show(ui, &scope, &locale, route_collection, s);
            },
        );
    }

    /// The Status choice: lists the chosen kind of rows (a load, since each kind comes from its own call).
    fn set_status(&self, value: &str) {
        lock(&self.shared).status = ListStatus::from_value(value);
        self.load();
    }

    /// The page state segment: Active, Archived or Trashed (a load, since the server filters by state).
    fn set_page_state(&self, index: i32) {
        lock(&self.shared).state_index = usize::try_from(index).unwrap_or(0);
        self.load();
    }

    /// Picks or unpicks a page type in the Type filter, and draws the list again.
    fn toggle_type(&self, slug: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut guard = lock(&self.shared);
        toggle(&mut guard.types, slug);
        show(
            &ui,
            &self.scope,
            &self.locale,
            self.route_collection,
            &guard,
        );
    }

    /// The search box: filters the rows by title, slug and type name.
    fn search(&self, text: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut guard = lock(&self.shared);
        guard.query = text.to_string();
        show(
            &ui,
            &self.scope,
            &self.locale,
            self.route_collection,
            &guard,
        );
    }

    /// Draws the page again from the shared state.
    fn redraw(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let guard = lock(&self.shared);
        show(
            &ui,
            &self.scope,
            &self.locale,
            self.route_collection,
            &guard,
        );
    }

    /// The List or Tree segment (0 or 1).
    fn set_view(&self, index: i32) {
        lock(&self.shared).tree = index == 1;
        self.redraw();
    }

    /// Shows or hides the children of a page in the tree view.
    fn toggle_expand(&self, page_id: &str) {
        {
            let mut guard = lock(&self.shared);
            if !guard.collapsed.remove(page_id) {
                guard.collapsed.insert(page_id.to_string());
            }
        }
        self.redraw();
    }

    /// Opens the New page dialog with the first page type selected, at the top level.
    fn open_new(&self) {
        self.begin_new(None);
    }

    /// Opens the New page dialog for a page under `page_id` (its "New subpage"). Needs edit on the page.
    fn open_new_under(&self, page_id: &str) {
        let allowed = lock(&self.shared)
            .pages
            .iter()
            .find(|p| p.id == page_id)
            .is_some_and(|p| can_edit(parse_access(&p.my_access)));
        if allowed {
            self.begin_new(Some(page_id.to_string()));
        }
    }

    /// Opens the New page dialog with the first page type selected. `parent` is the page the new page goes under.
    fn begin_new(&self, parent: Option<String>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let label = {
            let mut guard = lock(&self.shared);
            guard.new_open = true;
            guard.new_error.clear();
            guard.new_page_type = guard
                .page_types
                .first()
                .map(|c| c.slug.clone())
                .unwrap_or_default();
            let label = parent
                .as_deref()
                .and_then(|id| guard.pages.iter().find(|p| p.id == id))
                .map(|p| title_or_untitled(&localized(&p.title, &self.locale)))
                .unwrap_or_default();
            guard.new_parent = parent;
            label
        };
        ui.show_new_parent(&label);
        self.show_new(&ui);
        let page_type = lock(&self.shared).new_page_type.clone();
        if !page_type.is_empty() {
            self.pick_new_page_type(&page_type);
        }
    }

    fn close_new(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        {
            let mut guard = lock(&self.shared);
            guard.new_open = false;
            guard.new_parent = None;
        }
        ui.show_new_parent("");
        self.show_new(&ui);
    }

    /// Loads the templates of a page type (of this collection) into the New page dialog.
    fn pick_new_page_type(&self, slug: &str) {
        let Some(_ui) = self.ui.upgrade() else { return };
        lock(&self.shared).new_page_type = slug.to_string();
        let collection = self.route_collection.slug();
        let page_type = slug.to_string();
        let shared = self.shared.clone();
        self.run(
            move |api, token| async move { api.content_templates(&token, collection).await },
            move |ui, result| {
                let mut s = lock(&shared);
                match result {
                    Ok(templates) => {
                        s.new_error.clear();
                        // The first template is the default; the dialog shows (id, title) pairs of this page type.
                        let rows: Vec<(String, String)> = templates
                            .iter()
                            .filter(|t| t.page_type == page_type)
                            .map(|t| (t.id.clone(), localized(&t.title, FALLBACK_LOCALE)))
                            .collect();
                        ui.show_new_dialog(s.new_open, page_type_choices(&s.page_types), rows, "");
                    }
                    Err(e) => {
                        s.new_error = space_page_kit::page_data::error_text(&e);
                        ui.show_new_dialog(
                            s.new_open,
                            page_type_choices(&s.page_types),
                            Vec::new(),
                            &s.new_error,
                        );
                    }
                }
            },
        );
    }

    /// Creates a page of `page_type` in this scope and collection, and opens it in edit mode. Empty slug means "from the
    /// title". The title is required. An empty template id starts a blank page.
    fn create(&self, page_type: &str, title: &str, slug: &str, template: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let title = title.trim().to_string();
        if title.is_empty() {
            lock(&self.shared).new_error = "Give the page a title.".to_string();
            self.show_new(&ui);
            return;
        }
        let slug = match slug.trim() {
            "" => slug_from_title(&title),
            typed => typed.to_string(),
        };
        if !valid_slug(&slug) {
            lock(&self.shared).new_error =
                "The address may use lowercase letters, digits and single hyphens.".to_string();
            self.show_new(&ui);
            return;
        }
        let parent_id = lock(&self.shared).new_parent.clone();
        let body = CreatePage {
            scope_kind: self.scope.to_page_scope().kind,
            scope_id: self.scope.id().map(str::to_string),
            collection: self.route_collection.slug().to_string(),
            page_type: page_type.to_string(),
            slug,
            title,
            parent_id,
            template_id: (!template.is_empty()).then(|| template.to_string()),
        };
        let scope = self.scope.clone();
        let route_collection = self.route_collection;
        let shared = self.shared.clone();
        self.run(
            move |api, token| async move { api.create_content_page(&token, &body).await },
            move |ui, result| match result {
                Ok(created) => {
                    {
                        let mut guard = lock(&shared);
                        guard.new_open = false;
                        guard.new_parent = None;
                    }
                    ui.navigate(&page_route(&scope, route_collection, &created.id, true));
                }
                Err(e) => {
                    let text = space_page_kit::page_data::error_text(&e);
                    lock(&shared).new_error = text.clone();
                    ui.show_notice(&text);
                }
            },
        );
    }

    /// Opens a page (`edit` opens it in edit mode, where the page opens the caller's draft).
    fn open(&self, page_id: &str, edit: bool) {
        let Some(ui) = self.ui.upgrade() else { return };
        ui.navigate(&page_route(
            &self.scope,
            self.route_collection,
            page_id,
            edit,
        ));
    }

    /// Opens the move dialog for a page. The current scope is left out of the targets.
    fn open_move(&self, page_id: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let s = lock(&self.shared);
        let Some(page) = s.pages.iter().find(|p| p.id == page_id) else {
            return;
        };
        if !can_manage(parse_access(&page.my_access)) {
            return;
        }
        let labels: Vec<String> = move_targets(&self.scope, &s.scope_choices)
            .into_iter()
            .map(|c| c.label)
            .collect();
        ui.show_move_dialog(page_id, labels);
    }

    /// Moves a page to the target at `index` of the move targets (after its scope picker). Needs manage on both scopes; the
    /// target's access is not known here, so the server's answer is the check (see WIRING, UNSURE).
    fn move_to(&self, page_id: &str, index: i32) {
        let Some(_ui) = self.ui.upgrade() else { return };
        let target = {
            let s = lock(&self.shared);
            let Some(page) = s.pages.iter().find(|p| p.id == page_id) else {
                return;
            };
            let from = parse_access(&page.my_access);
            if !can_move(from, Access::Manage) {
                return;
            }
            let targets = move_targets(&self.scope, &s.scope_choices);
            match usize::try_from(index).ok().and_then(|i| targets.get(i)) {
                Some(t) => t.scope.clone(),
                None => return,
            }
        };
        let body = space_client::content::MovePage {
            scope_kind: target.to_page_scope().kind,
            scope_id: target.id().map(str::to_string),
        };
        let id = page_id.to_string();
        self.run(
            move |api, token| async move { api.move_content_page(&token, &id, &body).await },
            move |ui, result| match result {
                // The page left this scope: reload the list, which no longer has it.
                Ok(_) => ui.ask_reload(),
                Err(e) => ui.show_notice(&space_page_kit::page_data::error_text(&e)),
            },
        );
    }

    /// Opens the Move under dialog for a page: the choices are the top level and the pages of the collection, in tree order,
    /// without the page and the pages under it. The server refuses a cycle too.
    fn open_move_under(&self, page_id: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let choices = {
            let s = lock(&self.shared);
            let Some(page) = s.pages.iter().find(|p| p.id == page_id) else {
                return;
            };
            if !can_manage(parse_access(&page.my_access)) {
                return;
            }
            let nodes = tree_nodes(&s.pages);
            let excluded = subtree_ids(&nodes, page_id);
            let matches: Vec<bool> = s.pages.iter().map(|p| !excluded.contains(&p.id)).collect();
            let mut choices = vec![(String::new(), "Top level".to_string())];
            for line in tree_lines(&nodes, &matches, &HashSet::new()) {
                let p = &s.pages[line.node];
                let title = title_or_untitled(&localized(&p.title, &self.locale));
                choices.push((
                    p.id.clone(),
                    format!("{}{}", "    ".repeat(line.depth), title),
                ));
            }
            choices
        };
        ui.show_move_under(page_id, choices);
    }

    /// Moves a page under `parent` (empty: the top level). Needs manage on the page; a page cannot go under itself or its own
    /// descendants.
    fn move_under(&self, page_id: &str, parent: &str) {
        let under_itself = {
            let s = lock(&self.shared);
            let Some(page) = s.pages.iter().find(|p| p.id == page_id) else {
                return;
            };
            if !can_manage(parse_access(&page.my_access)) {
                return;
            }
            !parent.is_empty() && subtree_ids(&tree_nodes(&s.pages), page_id).contains(parent)
        };
        if under_itself {
            return;
        }
        let id = page_id.to_string();
        let patch = PatchPage {
            parent_id: Some((!parent.is_empty()).then(|| parent.to_string())),
            ..PatchPage::default()
        };
        self.run(
            move |api, token| async move { api.update_content_page(&token, &id, &patch).await },
            move |ui, result| match result {
                Ok(_) => ui.ask_reload(),
                Err(e) => ui.show_notice(&space_page_kit::page_data::error_text(&e)),
            },
        );
    }

    /// Moves a page up (-1) or down (+1) among its siblings by PATCHing positions. Needs manage on the page.
    fn move_step(&self, page_id: &str, direction: i32) {
        let moves = {
            let s = lock(&self.shared);
            let Some(page) = s.pages.iter().find(|p| p.id == page_id) else {
                return;
            };
            if !can_manage(parse_access(&page.my_access)) {
                return;
            }
            sibling_moves(&tree_nodes(&s.pages), page_id, i64::from(direction))
        };
        if moves.is_empty() {
            return;
        }
        self.run(
            move |api, token| async move {
                for (id, position) in moves {
                    let patch = PatchPage {
                        position: Some(position),
                        ..PatchPage::default()
                    };
                    api.update_content_page(&token, &id, &patch).await?;
                }
                Ok(())
            },
            move |ui, result| match result {
                Ok(()) => ui.ask_reload(),
                Err(e) => ui.show_notice(&space_page_kit::page_data::error_text(&e)),
            },
        );
    }

    /// Sets a page public or internal (manage only).
    fn set_visibility(&self, page_id: &str, public: bool) {
        let visibility = if public {
            Visibility::Public
        } else {
            Visibility::Internal
        };
        let id = page_id.to_string();
        self.run(
            move |api, token| async move {
                api.update_content_page(
                    &token,
                    &id,
                    &PatchPage {
                        visibility: Some(visibility),
                        ..PatchPage::default()
                    },
                )
                .await
            },
            move |ui, result| match result {
                Ok(_) => ui.ask_reload(),
                Err(e) => ui.show_notice(&space_page_kit::page_data::error_text(&e)),
            },
        );
    }

    /// Archives, unarchives, trashes or restores a page (manage only; see [`state_patch`]).
    fn change_state(&self, page_id: &str, action: &str) {
        let Some(patch) = state_patch(action) else {
            return;
        };
        let id = page_id.to_string();
        self.run(
            move |api, token| async move { api.update_content_page(&token, &id, &patch).await },
            move |ui, result| match result {
                Ok(_) => ui.ask_reload(),
                Err(e) => ui.show_notice(&space_page_kit::page_data::error_text(&e)),
            },
        );
    }

    /// Deletes a page permanently (the server refuses unless it is trashed). The window asks for confirmation first.
    fn delete(&self, page_id: &str) {
        let id = page_id.to_string();
        self.run(
            move |api, token| async move { api.delete_content_page(&token, &id).await },
            move |ui, result| match result {
                Ok(_) => ui.ask_reload(),
                Err(e) => ui.show_notice(&space_page_kit::page_data::error_text(&e)),
            },
        );
    }

    /// Runs `work` on the session's data (a worker), then `done` on the UI thread. With no session source, nothing happens.
    fn run<T, F, Fut, D>(&self, work: F, done: D)
    where
        T: Send + 'static,
        F: FnOnce(Arc<space_client::api::ApiClient>, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, ClientError>>,
        D: FnOnce(&W, Result<T, ClientError>) + Send + 'static,
    {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        if let Some(source) = source {
            source.fetch(&self.ui, work, done);
        }
    }

    fn show_new(&self, ui: &W) {
        let s = lock(&self.shared);
        ui.show_new_dialog(
            s.new_open,
            page_type_choices(&s.page_types),
            Vec::new(),
            &s.new_error,
        );
    }
}

/// Adds `value` to `list` when it is not there, and takes it out when it is.
fn toggle(list: &mut Vec<String>, value: &str) {
    match list.iter().position(|v| v == value) {
        Some(i) => {
            list.remove(i);
        }
        None => list.push(value.to_string()),
    }
}

/// The page type choices of the New page dialog: (slug, label).
fn page_type_choices(page_types: &[PageType]) -> Vec<(String, String)> {
    page_types
        .iter()
        .map(|c| (c.slug.clone(), c.name.clone()))
        .collect()
}

/// The Type filter's choices: one per page type of the collection, in the collection's order, with the picked ones checked.
pub fn type_choices(page_types: &[PageType], picked: &[String]) -> Vec<TypeChoice> {
    page_types
        .iter()
        .map(|c| TypeChoice {
            value: c.slug.clone(),
            label: c.name.clone(),
            badge: c
                .name
                .chars()
                .next()
                .map(|ch| ch.to_uppercase().collect::<String>())
                .unwrap_or_default(),
            checked: picked.contains(&c.slug),
        })
        .collect()
}

/// The Type filter's summary: the labels of the picked types, joined with ", ". Empty when none is picked.
pub fn type_summary(page_types: &[PageType], picked: &[String]) -> String {
    type_choices(page_types, picked)
        .into_iter()
        .filter(|c| c.checked)
        .map(|c| c.label)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A row's first cell: its title, or "Untitled" when it has none.
fn title_or_untitled(title: &str) -> String {
    if title.trim().is_empty() {
        "Untitled".to_string()
    } else {
        title.to_string()
    }
}

/// The rows of the published list: the pages the type filter and the search keep. The list view keeps the server's order.
/// The tree view (`tree`) lists the pages depth-first, with the ancestors of the kept pages; a search opens every branch.
fn published_rows(s: &Shared, locale: &str, tree: bool) -> Vec<ListEntry> {
    let rows: Vec<PageRow> = s
        .pages
        .iter()
        .map(|p| page_row(p, locale, &s.page_types))
        .collect();
    let matches: Vec<bool> = s
        .pages
        .iter()
        .zip(&rows)
        .map(|(p, r)| {
            type_passes(&s.types, &p.page_type)
                && matches_query(&r.title, &r.slug, &r.type_name, &s.query)
        })
        .collect();
    let nodes = tree_nodes(&s.pages);
    let steps = sibling_steps(&nodes);
    let lines: Vec<TreeLine> = if tree {
        let open = HashSet::new();
        let collapsed = if s.query.trim().is_empty() {
            &s.collapsed
        } else {
            &open
        };
        tree_lines(&nodes, &matches, collapsed)
    } else {
        (0..nodes.len())
            .filter(|&i| matches[i])
            .map(|node| TreeLine {
                node,
                depth: 0,
                has_children: false,
                expanded: false,
            })
            .collect()
    };
    lines
        .into_iter()
        .map(|line| {
            let r = &rows[line.node];
            let (can_move_up, can_move_down) = steps[line.node];
            ListEntry {
                id: r.id.clone(),
                cells: vec![
                    title_or_untitled(&r.title),
                    r.slug.clone(),
                    r.type_name.clone(),
                    r.status.to_string(),
                    r.visibility.to_string(),
                    r.updated.clone(),
                    r.author.clone(),
                    String::new(),
                ],
                public: r.public,
                can_edit: can_edit(r.access),
                can_manage: can_manage(r.access),
                indent: line.depth as i32,
                expandable: line.has_children,
                expanded: line.expanded,
                can_move_up,
                can_move_down,
            }
        })
        .collect()
}

/// The page tree of a list of pages: each page's id, parent and position.
fn tree_nodes(pages: &[PageSummary]) -> Vec<TreeNode<'_>> {
    pages
        .iter()
        .map(|p| TreeNode {
            id: p.id.as_str(),
            parent: p.parent_id.as_deref(),
            position: p.position,
        })
        .collect()
}

/// A page in the tree as the tree functions see it: its id, its parent's id (None at the top) and its place among its siblings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeNode<'a> {
    pub id: &'a str,
    pub parent: Option<&'a str>,
    pub position: i64,
}

/// One line of the tree view: the node's index in the list the tree was built from, its depth, whether it has children in
/// the view, and whether they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeLine {
    pub node: usize,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
}

/// Whether a collection's pages form a tree (the wiki and the docs): only they get the tree view and the subpage actions.
pub fn hierarchical(collection: Collection) -> bool {
    matches!(collection, Collection::Wiki | Collection::Docs)
}

/// The parent of each node, when the parent is in `nodes`. A parent that is not in the list (a page the list leaves out)
/// makes the node a top-level one, so the tree and the sibling moves agree on the groups.
fn effective_parents<'a>(nodes: &[TreeNode<'a>]) -> Vec<Option<&'a str>> {
    let ids: HashSet<&str> = nodes.iter().map(|n| n.id).collect();
    nodes
        .iter()
        .map(|n| n.parent.filter(|p| ids.contains(p)))
        .collect()
}

/// Siblings in their order: by position, then by id (a fixed order when positions tie).
fn sort_siblings(indices: &mut [usize], nodes: &[TreeNode<'_>]) {
    indices
        .sort_by(|&a, &b| (nodes[a].position, nodes[a].id).cmp(&(nodes[b].position, nodes[b].id)));
}

/// The lines of the tree view, depth-first: every node whose `matches` entry is true, with its ancestors, each parent before
/// its children and siblings by position. The children of a node whose id is in `collapsed` are left out. Nodes in a parent
/// cycle are unreachable from the top and left out.
pub fn tree_lines(
    nodes: &[TreeNode<'_>],
    matches: &[bool],
    collapsed: &HashSet<String>,
) -> Vec<TreeLine> {
    let index: HashMap<&str, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    let parents: Vec<Option<usize>> = effective_parents(nodes)
        .into_iter()
        .map(|p| p.and_then(|p| index.get(p).copied()))
        .collect();
    let mut keep = vec![false; nodes.len()];
    for start in (0..nodes.len()).filter(|&i| matches[i]) {
        let mut cur = Some(start);
        while let Some(i) = cur {
            if keep[i] {
                break;
            }
            keep[i] = true;
            cur = parents[i];
        }
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    let mut roots = Vec::new();
    for i in (0..nodes.len()).filter(|&i| keep[i]) {
        match parents[i] {
            Some(p) => children[p].push(i),
            None => roots.push(i),
        }
    }
    sort_siblings(&mut roots, nodes);
    for kids in &mut children {
        sort_siblings(kids, nodes);
    }
    let mut lines = Vec::new();
    for root in roots {
        push_tree_lines(root, 0, nodes, &children, collapsed, &mut lines);
    }
    lines
}

/// Adds node `i` at `depth`, then its children when they are shown.
fn push_tree_lines(
    i: usize,
    depth: usize,
    nodes: &[TreeNode<'_>],
    children: &[Vec<usize>],
    collapsed: &HashSet<String>,
    out: &mut Vec<TreeLine>,
) {
    let has_children = !children[i].is_empty();
    let expanded = has_children && !collapsed.contains(nodes[i].id);
    out.push(TreeLine {
        node: i,
        depth,
        has_children,
        expanded,
    });
    if expanded {
        for &kid in &children[i] {
            push_tree_lines(kid, depth + 1, nodes, children, collapsed, out);
        }
    }
}

/// Whether each node has a sibling above it and one below it, as (can move up, can move down).
pub fn sibling_steps(nodes: &[TreeNode<'_>]) -> Vec<(bool, bool)> {
    let parents = effective_parents(nodes);
    let mut groups: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (i, parent) in parents.iter().enumerate() {
        groups.entry(*parent).or_default().push(i);
    }
    let mut steps = vec![(false, false); nodes.len()];
    for group in groups.values_mut() {
        sort_siblings(group, nodes);
        let last = group.len() - 1;
        for (rank, &i) in group.iter().enumerate() {
            steps[i] = (rank > 0, rank < last);
        }
    }
    steps
}

/// The position changes of a Move up (`direction` -1) or Move down (+1) of page `id`, as (page id, new position). Usually
/// the page and the sibling it trades with swap positions. When the siblings' positions tie, the siblings are renumbered in
/// their new order. Empty when there is no sibling that way, or the page is not in `nodes`.
pub fn sibling_moves(nodes: &[TreeNode<'_>], id: &str, direction: i64) -> Vec<(String, i64)> {
    let Some(me) = nodes.iter().position(|n| n.id == id) else {
        return Vec::new();
    };
    let parents = effective_parents(nodes);
    let mut siblings: Vec<usize> = (0..nodes.len())
        .filter(|&i| parents[i] == parents[me])
        .collect();
    sort_siblings(&mut siblings, nodes);
    let Some(rank) = siblings.iter().position(|&i| i == me) else {
        return Vec::new();
    };
    let other = rank as i64 + direction;
    if other < 0 || other >= siblings.len() as i64 {
        return Vec::new();
    }
    let other = other as usize;
    let distinct = siblings
        .windows(2)
        .all(|w| nodes[w[0]].position < nodes[w[1]].position);
    if distinct {
        let neighbour = siblings[other];
        return vec![
            (nodes[me].id.to_string(), nodes[neighbour].position),
            (nodes[neighbour].id.to_string(), nodes[me].position),
        ];
    }
    let mut order = siblings.clone();
    order.swap(rank, other);
    let mut moves = Vec::new();
    for (position, &i) in order.iter().enumerate() {
        let position = position as i64;
        if nodes[i].position != position {
            moves.push((nodes[i].id.to_string(), position));
        }
    }
    moves
}

/// The page `id` and every page under it, by id (the Move under dialog leaves them out).
pub fn subtree_ids(nodes: &[TreeNode<'_>], id: &str) -> HashSet<String> {
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for n in nodes {
        if let Some(parent) = n.parent {
            children.entry(parent).or_default().push(n.id);
        }
    }
    let mut out = HashSet::new();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        if out.insert(cur.to_string())
            && let Some(kids) = children.get(cur)
        {
            stack.extend(kids.iter().copied());
        }
    }
    out
}

/// The rows of the Drafts list (or of In review, `in_review_only`): the drafts the type filter and the search keep. Drafts
/// are edited by their members, so every draft row may open its draft and none may manage the page.
fn draft_rows(s: &Shared, in_review_only: bool) -> Vec<ListEntry> {
    s.drafts
        .iter()
        .filter(|d| !in_review_only || d.in_review)
        .filter(|d| type_passes(&s.types, &d.page_type))
        .filter(|d| {
            let kind = type_name(&s.page_types, &d.page_type);
            matches_query(&d.page_title, &d.slug, &kind, &s.query)
        })
        .map(|d| ListEntry {
            id: d.page_id.clone(),
            cells: vec![
                title_or_untitled(&d.page_title),
                d.slug.clone(),
                type_name(&s.page_types, &d.page_type),
                d.status.to_string(),
                d.visibility.to_string(),
                d.updated.clone(),
                d.author.clone(),
                String::new(),
            ],
            public: d.public,
            can_edit: true,
            can_manage: false,
            indent: 0,
            expandable: false,
            expanded: false,
            can_move_up: false,
            can_move_down: false,
        })
        .collect()
}

/// Draws the page from the shared state: the scope heading, the Type filter, the view toggle, the rows of the chosen Status
/// (filtered by the type filter and the search, as a list or a tree), the error.
fn show<W: HomeWindow>(ui: &W, scope: &Scope, locale: &str, collection: Collection, s: &Shared) {
    ui.show_scope(&scope_label(scope, collection, s.scope_name.as_deref()));
    ui.show_type_filter(
        type_choices(&s.page_types, &s.types),
        &type_summary(&s.page_types, &s.types),
    );
    // The tree view and the subpage actions are for the Active, published pages of the wiki and docs.
    let available = hierarchical(collection)
        && s.status == ListStatus::Published
        && matches!(page_state_at(s.state_index), PageState::Active);
    let tree = available && s.tree;
    ui.show_view(available, tree);
    // The window's row list is shared across scopes, so a state with no rows of this scope clears it (an error or a load in
    // flight must not leave another scope's rows on screen).
    if let Some(error) = &s.error {
        ui.show_rows(Vec::new());
        ui.show_state(LoadState::Error);
        ui.show_error(error);
        return;
    }
    if !s.loaded {
        ui.show_rows(Vec::new());
        ui.show_state(LoadState::Loading);
        return;
    }
    let rows = match s.status {
        ListStatus::Published => published_rows(s, locale, tree),
        ListStatus::Drafts => draft_rows(s, false),
        ListStatus::InReview => draft_rows(s, true),
    };
    ui.show_state(if rows.is_empty() {
        LoadState::Empty
    } else {
        LoadState::Loaded
    });
    ui.show_rows(rows);
}

/// The scope and collection's heading: "ATL · Wiki", "Company · Blog", "<Team name> · Wiki". `name` is the team's or
/// department's name when it is known; without it (the lists are still loading) a team or department reads "Team wiki: <id>".
pub fn scope_label(scope: &Scope, collection: Collection, name: Option<&str>) -> String {
    match (scope, name) {
        (Scope::Company, _) => format!("Company · {}", collection.label()),
        (Scope::Project { key, .. }, _) => format!("{key} · {}", collection.label()),
        (Scope::Team(_) | Scope::Department(_), Some(name)) => {
            format!("{name} · {}", collection.label())
        }
        (Scope::Team(id), None) => format!("Team wiki: {id}"),
        (Scope::Department(id), None) => format!("Department wiki: {id}"),
    }
}

/// The name of a team or department scope, from the teams or departments list `(id, name)`. None for the other scopes, and
/// when the list has no such id.
pub fn scope_name(
    scope: &Scope,
    teams: &[(String, String)],
    departments: &[(String, String)],
) -> Option<String> {
    let (list, id) = match scope {
        Scope::Team(id) => (teams, id),
        Scope::Department(id) => (departments, id),
        Scope::Company | Scope::Project { .. } => return None,
    };
    list.iter()
        .find(|(item, _)| item == id)
        .map(|(_, name)| name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_type(slug: &str, name: &str) -> PageType {
        PageType {
            collection: "wiki".into(),
            slug: slug.into(),
            name: name.into(),
            description: None,
            icon: "book".into(),
            color: None,
            mode: "page".into(),
            schema: Default::default(),
            features: serde_json::Value::Null,
            label_plural: None,
            routable: false,
            routable_path: None,
        }
    }

    #[test]
    fn headings_name_the_scope() {
        assert_eq!(
            scope_label(&Scope::Company, Collection::Blog, None),
            "Company · Blog"
        );
        assert_eq!(
            scope_label(
                &Scope::Project {
                    key: "ATL".into(),
                    id: "p1".into()
                },
                Collection::Wiki,
                None
            ),
            "ATL · Wiki"
        );
    }

    #[test]
    fn team_and_department_headings_use_the_name_and_fall_back_to_the_id() {
        assert_eq!(
            scope_label(&Scope::Team("t1".into()), Collection::Wiki, Some("Art")),
            "Art · Wiki"
        );
        assert_eq!(
            scope_label(
                &Scope::Department("d1".into()),
                Collection::Wiki,
                Some("Ops")
            ),
            "Ops · Wiki"
        );
        assert_eq!(
            scope_label(&Scope::Team("t1".into()), Collection::Wiki, None),
            "Team wiki: t1"
        );
        assert_eq!(
            scope_label(&Scope::Department("d1".into()), Collection::Wiki, None),
            "Department wiki: d1"
        );
    }

    #[test]
    fn scope_name_finds_the_team_or_department_in_its_list() {
        let teams = vec![("t1".to_string(), "Art".to_string())];
        let departments = vec![("d1".to_string(), "Ops".to_string())];
        assert_eq!(
            scope_name(&Scope::Team("t1".into()), &teams, &departments),
            Some("Art".into())
        );
        assert_eq!(
            scope_name(&Scope::Department("d1".into()), &teams, &departments),
            Some("Ops".into())
        );
        assert_eq!(
            scope_name(&Scope::Team("t1".into()), &[], &departments),
            None,
            "still loading"
        );
        assert_eq!(
            scope_name(&Scope::Department("t1".into()), &teams, &departments),
            None,
            "a department id is looked up among departments"
        );
        assert_eq!(scope_name(&Scope::Company, &teams, &departments), None);
    }

    #[test]
    fn page_type_choices_keep_order() {
        let types = vec![
            PageType {
                routable: true,
                routable_path: Some("/wiki/{slug}".into()),
                ..page_type("faq", "FAQ")
            },
            page_type("guide", "Guide"),
        ];
        assert_eq!(
            page_type_choices(&types),
            vec![
                ("faq".into(), "FAQ".into()),
                ("guide".into(), "Guide".into())
            ]
        );
    }

    #[test]
    fn the_status_choice_maps_its_values() {
        assert_eq!(ListStatus::from_value("published"), ListStatus::Published);
        assert_eq!(ListStatus::from_value("drafts"), ListStatus::Drafts);
        assert_eq!(ListStatus::from_value("review"), ListStatus::InReview);
        assert_eq!(ListStatus::from_value("nonsense"), ListStatus::Published);
    }

    #[test]
    fn the_segments_map_to_page_states() {
        assert!(matches!(page_state_at(0), PageState::Active));
        assert!(matches!(page_state_at(1), PageState::Archived));
        assert!(matches!(page_state_at(2), PageState::Trashed));
        assert!(matches!(page_state_at(9), PageState::Active));
    }

    #[test]
    fn state_actions_send_their_flag() {
        let archive = state_patch("archive").expect("archive");
        assert_eq!(archive.is_archived, Some(true));
        assert_eq!(archive.is_trashed, None);
        assert_eq!(
            state_patch("unarchive").expect("unarchive").is_archived,
            Some(false)
        );
        assert_eq!(state_patch("trash").expect("trash").is_trashed, Some(true));
        assert_eq!(
            state_patch("restore").expect("restore").is_trashed,
            Some(false)
        );
        assert!(state_patch("delete").is_none());
    }

    #[test]
    fn the_type_filter_toggles_and_names_the_picked_types() {
        let types = vec![page_type("guide", "Guide"), page_type("faq", "FAQ")];
        let mut picked = Vec::new();
        toggle(&mut picked, "faq");
        assert_eq!(picked, vec!["faq".to_string()]);
        toggle(&mut picked, "faq");
        assert!(picked.is_empty());

        picked.push("guide".to_string());
        let choices = type_choices(&types, &picked);
        assert!(choices[0].checked && !choices[1].checked);
        assert_eq!(choices[1].badge, "F");
        assert_eq!(type_summary(&types, &picked), "Guide");
        assert_eq!(type_summary(&types, &[]), "");
    }

    fn node<'a>(id: &'a str, parent: Option<&'a str>, position: i64) -> TreeNode<'a> {
        TreeNode {
            id,
            parent,
            position,
        }
    }

    /// The (id, depth) of each line, for comparing an order.
    fn order(nodes: &[TreeNode<'_>], lines: &[TreeLine]) -> Vec<(String, usize)> {
        lines
            .iter()
            .map(|l| (nodes[l.node].id.to_string(), l.depth))
            .collect()
    }

    fn pairs(list: &[(&str, usize)]) -> Vec<(String, usize)> {
        list.iter().map(|(id, d)| (id.to_string(), *d)).collect()
    }

    #[test]
    fn the_tree_lists_depth_first_by_position() {
        // a and f are top pages (f is first by position). a has c (0) and b (1) below it; c has d.
        let nodes = vec![
            node("a", None, 0),
            node("b", Some("a"), 1),
            node("c", Some("a"), 0),
            node("d", Some("c"), 0),
            node("e", None, 1),
            node("f", None, 0),
        ];
        let lines = tree_lines(&nodes, &[true; 6], &HashSet::new());
        assert_eq!(
            order(&nodes, &lines),
            pairs(&[("a", 0), ("c", 1), ("d", 2), ("b", 1), ("f", 0), ("e", 0)])
        );
        assert!(lines[0].has_children && lines[0].expanded);
        assert!(!lines[2].has_children && !lines[2].expanded);
    }

    #[test]
    fn a_collapsed_page_hides_its_children() {
        let nodes = vec![
            node("a", None, 0),
            node("b", Some("a"), 0),
            node("c", Some("b"), 0),
        ];
        let collapsed: HashSet<String> = ["a".to_string()].into_iter().collect();
        let lines = tree_lines(&nodes, &[true; 3], &collapsed);
        assert_eq!(order(&nodes, &lines), pairs(&[("a", 0)]));
        assert!(lines[0].has_children && !lines[0].expanded);
    }

    #[test]
    fn a_match_keeps_its_ancestors_and_drops_the_rest() {
        let nodes = vec![
            node("a", None, 0),
            node("b", Some("a"), 0),
            node("c", Some("b"), 0),
            node("x", None, 1),
            node("y", Some("x"), 0),
        ];
        let matches = [false, false, true, false, false];
        let lines = tree_lines(&nodes, &matches, &HashSet::new());
        assert_eq!(
            order(&nodes, &lines),
            pairs(&[("a", 0), ("b", 1), ("c", 2)])
        );
        assert!(lines[0].expanded && lines[1].expanded);
    }

    #[test]
    fn a_page_whose_parent_is_not_listed_is_at_the_top() {
        let nodes = vec![node("b", Some("gone"), 0), node("a", None, 1)];
        let lines = tree_lines(&nodes, &[true, true], &HashSet::new());
        assert_eq!(order(&nodes, &lines), pairs(&[("b", 0), ("a", 0)]));
        let steps = sibling_steps(&nodes);
        assert_eq!(steps, vec![(false, true), (true, false)]);
    }

    #[test]
    fn sibling_steps_say_where_a_page_can_move() {
        let nodes = vec![
            node("a", None, 0),
            node("b", None, 1),
            node("c", Some("a"), 0),
            node("d", Some("a"), 1),
        ];
        assert_eq!(
            sibling_steps(&nodes),
            vec![(false, true), (true, false), (false, true), (true, false)]
        );
    }

    #[test]
    fn a_move_swaps_positions_with_the_neighbour() {
        let nodes = vec![node("a", None, 0), node("b", None, 5), node("c", None, 9)];
        assert_eq!(
            sibling_moves(&nodes, "b", -1),
            vec![("b".to_string(), 0), ("a".to_string(), 5)]
        );
        assert_eq!(
            sibling_moves(&nodes, "b", 1),
            vec![("b".to_string(), 9), ("c".to_string(), 5)]
        );
        assert!(sibling_moves(&nodes, "a", -1).is_empty());
        assert!(sibling_moves(&nodes, "c", 1).is_empty());
        assert!(sibling_moves(&nodes, "missing", 1).is_empty());
    }

    #[test]
    fn a_move_among_tied_positions_renumbers_the_siblings() {
        // a, b and c tie at 0, so the id order is the order. Moving b up gives b, a, c: a and c change.
        let nodes = vec![node("a", None, 0), node("b", None, 0), node("c", None, 0)];
        assert_eq!(
            sibling_moves(&nodes, "b", -1),
            vec![("a".to_string(), 1), ("c".to_string(), 2)]
        );
    }

    #[test]
    fn a_move_stays_among_the_page_s_own_siblings() {
        let nodes = vec![
            node("a", None, 0),
            node("k", Some("a"), 0),
            node("l", Some("a"), 1),
            node("m", None, 1),
        ];
        // k is under a: its only sibling is l, not m at the top.
        assert_eq!(
            sibling_moves(&nodes, "k", 1),
            vec![("k".to_string(), 1), ("l".to_string(), 0)]
        );
        assert!(sibling_moves(&nodes, "k", -1).is_empty());
    }

    #[test]
    fn the_subtree_is_the_page_and_its_descendants() {
        let nodes = vec![
            node("a", None, 0),
            node("b", Some("a"), 0),
            node("c", Some("b"), 0),
            node("d", None, 1),
        ];
        let want: HashSet<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(subtree_ids(&nodes, "a"), want);
        let only_d: HashSet<String> = ["d".to_string()].into_iter().collect();
        assert_eq!(subtree_ids(&nodes, "d"), only_d);
    }

    #[test]
    fn only_wiki_and_docs_are_trees() {
        assert!(hierarchical(Collection::Wiki));
        assert!(hierarchical(Collection::Docs));
        assert!(!hierarchical(Collection::Blog));
        assert!(!hierarchical(Collection::Legal));
    }
}
