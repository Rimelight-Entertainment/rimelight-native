//! Assets (`/home/assets`, `/p/:key/assets`, `/company/assets`): the shared drive page (`packages/drive_ui`) wired to Space.
//!
//! The page's logic is [`DriveController`], one per drive, and the upload queue ([`UploadQueue`]). This module is the window
//! side. It maps the controller's [`DriveView`] and the queue's [`UploadView`] onto the `AssetsState` global
//! (`ui/drive-page.slint`), answers the global's callbacks, and resolves each route to its drive.
//!
//! The drive of a route: Home > Personal is the caller's `user:` drive, Company > Information is `org:org`, and a project's
//! Assets is `project:<id>` for the project whose key is in the route. The drive list comes from `GET /drives`. A drive the
//! list does not have is not shown.
//!
//! Thumbnails are fetched through the transport for the files the grid or list shows (the window reports that range), and
//! decoded on the worker. The decoded ones are kept up to [`THUMB_CACHE`], dropping the ones off screen first. Uploads run threads in the queue, so they are native only: on the web the page says so.
//!
//! The window state is the thread-local [`ACTIVE`], used on the UI thread only. Transport replies, thumbnails and the
//! controllers' change notices arrive on other threads and reach the window through `slint::invoke_from_event_loop`.
//! Every reply carries the open's generation, and a reply for an older open is dropped.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use audit_ui::{AuditController, AuditFilter, AuditRow};
use drive_ui::admin::{AssignmentsAdmin, RolesAdmin, TagsAdmin};
use drive_ui::upload::{UploadItem, UploadQueue, UploadState, UploadView};
use drive_ui::{
    DownloadItem, DownloadQueue, DriveController, DriveError, DriveRef, DriveSearch,
    DriveTransport, DriveView, FileRow, ItemRef, PathCrumb, Pending, SearchHit, SortKey, ThumbJob,
    ThumbQueue, TransferMode, TypeFilter, ViewMode,
};
use rimelight_shell::workspace::app_data_folder;
use serde_json::Value;
use slint::{
    ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode,
    VecModel, Weak,
};
use space_client::drive::{SpaceAdminTransport, SpaceDrive};
use space_page_kit::calendar::Date;
use space_page_kit::dates;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, decode_picture, picture};
use space_page_kit::projects;
use space_proto::people::OrgTreeEntry;

use super::workspace::APP_FOLDER;
use crate::slint_ui::clipboard;
use crate::slint_ui::{
    AdminPagesState, AppWindow, AssetsState, AuditRowItem, DriveAssignmentItem, DriveCrumb,
    DriveFileItem, DriveFolderItem, DrivePendingKind, DrivePermissionItem, DriveRefItem,
    DriveRoleItem, DriveTagItem, DriveTagOption, DriveTargetOption, DriveUploadItem, Icons,
    SelectOption, TableRow, TransfersState, TreeRow,
};

/// How many decoded thumbnails are kept. When there are more, the ones the window no longer shows are dropped.
const THUMB_CACHE: usize = 256;

/// How many times a thumbnail fetch that failed is tried again (on a later visible-range change).
const THUMB_TRIES: u8 = 3;

/// How long the search waits after the last keystroke before it asks the server.
const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// Uploads run threads in the queue, so they exist off the web.
const UPLOADS_SUPPORTED: bool = cfg!(not(target_arch = "wasm32"));

/// The native file picker is desktop only: web and Android have no picker here.
const PICKER_SUPPORTED: bool = cfg!(not(any(target_arch = "wasm32", target_os = "android")));

/// The notice on a platform without the file picker.
const NO_PICKER: &str = "Uploads are not available on this platform yet.";

/// The notice when a downloaded file cannot be opened here.
const NO_OPENER: &str = "Files open in the desktop app for now.";

/// The notice on a platform without the save and folder dialogs.
const NO_DOWNLOAD_PICKER: &str = "Downloads are not available on this platform yet.";

type Thumbs = HashMap<String, SharedPixelBuffer<Rgba8Pixel>>;

// ---------------------------------------------------------------------------------------------------------------------
// Routes and drives
// ---------------------------------------------------------------------------------------------------------------------

/// Where an Assets route's drive comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Home > Personal: the caller's own drive.
    Personal,
    /// Company > Information: the organisation's drive.
    Org,
    /// A project's Assets, by the project's key (the `:key` of its `/p/:key/...` pages).
    Project(String),
}

/// The scope of an Assets route, or `None` for any other route.
pub fn scope_of(route: &str) -> Option<Scope> {
    let parts: Vec<&str> = route.split('/').filter(|part| !part.is_empty()).collect();
    match parts.as_slice() {
        ["home", "assets"] => Some(Scope::Personal),
        ["company", "assets"] => Some(Scope::Org),
        ["p", key, "assets"] => Some(Scope::Project((*key).to_owned())),
        _ => None,
    }
}

/// The drive id of `scope`, given the drive ids the list has. `project_id` is the project's id for a project scope. `None`
/// when the list does not have the drive.
fn drive_id_for(scope: &Scope, listed: &[String], project_id: Option<String>) -> Option<String> {
    let id = match scope {
        Scope::Personal => listed.iter().find(|id| id.starts_with("user:"))?.clone(),
        Scope::Org => "org:org".to_owned(),
        Scope::Project(_) => format!("project:{}", project_id?),
    };
    listed.contains(&id).then_some(id)
}

/// The drive ids of a `GET /drives` reply (`{"drives": [{"id": ...}]}`).
fn listed_drive_ids(value: &Value) -> Vec<String> {
    value
        .get("drives")
        .and_then(Value::as_array)
        .map(|drives| {
            drives
                .iter()
                .filter_map(|drive| drive.get("id").and_then(Value::as_str))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Org,
    Project,
    User,
    Other,
}

fn kind_of(drive: &str) -> Kind {
    if drive.starts_with("org:") {
        Kind::Org
    } else if drive.starts_with("project:") {
        Kind::Project
    } else if drive.starts_with("user:") {
        Kind::User
    } else {
        Kind::Other
    }
}

/// Whether items may go from drive `from` to drive `to` by `mode`. An org drive copies and moves to projects and people. A
/// project copies to people only. A person's drive has no targets. The server enforces the same rules.
pub fn transfer_allowed(from: &str, to: &str, mode: TransferMode) -> bool {
    matches!(
        (kind_of(from), kind_of(to), mode),
        (Kind::Org, Kind::Project | Kind::User, _)
            | (Kind::Project, Kind::User, TransferMode::Copy)
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// Window state
// ---------------------------------------------------------------------------------------------------------------------

/// The services of the signed-in session: the transport, the upload queue and the download queue. Made at session start.
#[derive(Clone)]
struct Services {
    transport: Arc<SpaceDrive>,
    /// The app-wide drive search (the command palette's drive rows). It reads the drive list once per session.
    search: DriveSearch,
    queue: Option<UploadQueue>,
    /// The downloads in flight. App-wide, so the transfers dock shows them whichever page is open.
    downloads: DownloadQueue,
    /// The listing thumbnails, fetched a few at a time.
    thumbs: ThumbQueue,
    /// The admin pages' controllers. `None` when the window is not there to draw them.
    admin: Option<AdminServices>,
}

/// The controllers of the admin pages: Admin > Content (asset tags, asset roles, asset access) and Admin > Security (the audit
/// log). Made at session start, over the origin-rooted admin transport.
#[derive(Clone)]
struct AdminServices {
    transport: Arc<SpaceAdminTransport>,
    tags: TagsAdmin,
    roles: RolesAdmin,
    assign: AssignmentsAdmin,
    audit: AuditController,
}

/// The admin routes, origin-rooted (the Space API lives under `/v1`).
const ADMIN_TAGS: &str = "/v1/admin/drive/tags";
const ADMIN_ROLES: &str = "/v1/admin/drive/roles";
const ADMIN_ASSIGNMENTS: &str = "/v1/admin/drive/assignments";
const ADMIN_AUDIT: &str = "/v1/admin/audit";
const ADMIN_DRIVES: &str = "/v1/drive/drives";
const ADMIN_PEOPLE: &str = "/v1/org/tree";

/// The page on screen: its route's scope, its controller and what the window has drawn.
#[derive(Default)]
struct Active {
    /// Bumped by each open and each session start. Replies for an older generation are dropped.
    generation: u64,
    ctl: Option<DriveController>,
    thumbs: Thumbs,
    thumbs_asked: HashSet<String>,
    /// Thumbnail fetches that failed, per file. A file is not asked again after [`THUMB_TRIES`] failures.
    thumb_failures: HashMap<String, u8>,
    /// The dialog and the inspected item the window last drew. A change resets the text fields they show.
    dialog_key: Option<String>,
    inspector_key: Option<String>,
    /// A notice of the window itself (not the controller), such as a platform without the file picker.
    platform_notice: String,
}

thread_local! {
    static ACTIVE: RefCell<Active> = RefCell::new(Active::default());
    static WINDOW: RefCell<Option<Weak<AppWindow>>> = const { RefCell::new(None) };
    static DATA: RefCell<Option<DataCell>> = const { RefCell::new(None) };
    static SERVICES: RefCell<Option<Services>> = const { RefCell::new(None) };
    static SEARCH: RefCell<Option<Timer>> = const { RefCell::new(None) };
    static REVEAL: RefCell<Option<Reveal>> = const { RefCell::new(None) };
}

/// An item to reveal in a drive's Assets page: the folder to open, then the item to select and inspect.
struct Reveal {
    drive_id: String,
    folder: Option<String>,
    item: ItemRef,
}

/// Wires the Assets page into the window: the `is-assets-route` answer and the `AssetsState` callbacks. Call it once, when
/// the window is built. `data` is the session's data cell: the session driver fills it when the user signs in.
pub fn wire(ui: &AppWindow, data: DataCell) {
    DATA.with(|cell| *cell.borrow_mut() = Some(data));
    WINDOW.with(|cell| *cell.borrow_mut() = Some(ui.as_weak()));
    ui.on_is_assets_route(|route| scope_of(route.as_str()).is_some());

    let state = ui.global::<AssetsState>();
    state.on_route_opened(|route| route_opened(route.as_str()));
    state.on_error_dismissed(|| act(|ctl| ctl.clear_error()));
    state.on_crumb_picked(|id| crumb_picked(id.as_str()));
    state.on_search_changed(|query| search_changed(query.to_string()));
    state.on_visible_range_changed(visible_range_changed);
    state.on_type_picked(|index| act(|ctl| ctl.set_type_filter(type_of_index(index))));
    state.on_tag_picked(|tag| {
        let tag = tag.to_string();
        act(move |ctl| ctl.set_tag_filter(if tag.is_empty() { None } else { Some(tag) }));
    });
    state.on_sort_picked(sort_picked);
    state.on_view_picked(|grid| {
        act(|ctl| ctl.set_view_mode(if grid { ViewMode::Grid } else { ViewMode::List }));
    });
    state.on_new_folder_clicked(|| act(|ctl| ctl.open_new_folder()));
    state.on_upload_clicked(upload_clicked);
    state.on_upload_folder_clicked(upload_folder_clicked);
    state.on_trash_view_clicked(|| act(|ctl| ctl.toggle_trash()));
    state.on_tree_folder_clicked(|id| {
        let folder = (!id.is_empty()).then(|| id.to_string());
        act(|ctl| ctl.open_folder(folder))
    });
    state.on_tree_folder_toggled(|id, expanded| {
        let folder = (!id.is_empty()).then(|| id.to_string());
        act(|ctl| ctl.tree_toggle(folder, expanded))
    });
    state.on_item_clicked(|kind, id, ctrl, shift| {
        item_clicked(kind.as_str(), id.as_str(), ctrl, shift)
    });
    // Double clicks come from item_clicked (see there); the toolkit's own double click is not used.
    state.on_item_double_clicked(|_, _| {});
    state.on_item_action(|action, kind, id| {
        item_action(action.as_str(), kind.as_str(), id.as_str())
    });
    state.on_item_dropped(|kind, id, target| {
        item_dropped(kind.as_str(), id.as_str(), target.as_str())
    });
    state.on_download_clicked(|| {
        if let Some(id) = inspected_file() {
            item_action("download", "file", &id);
        }
    });
    state.on_rename_clicked(|| {
        act(|ctl| {
            if let Some(item) = ctl.view().inspector {
                ctl.open_rename(item);
            }
        });
    });
    state.on_trash_clicked(|| {
        act(|ctl| {
            if let Some(item) = ctl.view().inspector {
                ctl.select(item);
                ctl.trash(false);
            }
        });
    });
    state.on_tags_saved(|text| {
        if let Some(id) = inspected_file() {
            let tags: Vec<String> = text
                .as_str()
                .split(',')
                .map(str::trim)
                .filter(|tag| !tag.is_empty())
                .map(str::to_owned)
                .collect();
            act(move |ctl| ctl.set_tags(&id, tags));
        }
    });
    state.on_public_set(|public| {
        if let Some(id) = inspected_file() {
            act(move |ctl| ctl.set_public(&id, public));
        }
    });
    state.on_copy_link_clicked(copy_link);
    state.on_ref_clicked(|_index| set_notice("Open the item from its own page."));
    let transfers = ui.global::<TransfersState>();
    transfers.on_pause_requested(|id| upload_action(id.as_str(), |queue, id| queue.pause(id)));
    transfers.on_resume_requested(|id| upload_action(id.as_str(), |queue, id| queue.resume(id)));
    transfers.on_cancel_requested(|id| upload_action(id.as_str(), |queue, id| queue.cancel(id)));
    transfers.on_retry_requested(|id| upload_action(id.as_str(), |queue, id| queue.retry(id)));
    transfers.on_accept_name_requested(|id| {
        upload_action(id.as_str(), |queue, id| queue.accept_suggestion(id))
    });
    state.on_dialog_dismissed(|| act(|ctl| ctl.close_pending()));
    state.on_dialog_submitted(|name| dialog_submitted(name.as_str()));
    state.on_dialog_suggestion_accepted(|| act(|ctl| ctl.accept_conflict()));
    state.on_dialog_confirmed(|| {
        act(|ctl| match ctl.view().pending {
            Some(Pending::ConfirmTrashReferenced { .. }) => ctl.confirm_referenced(),
            Some(Pending::ConfirmPurge { .. }) => ctl.confirm_purge(),
            _ => {}
        });
    });
    state.on_picker_opened(|folder| {
        let folder = folder.to_string();
        act(move |ctl| {
            ctl.move_picker(if folder.is_empty() {
                None
            } else {
                Some(folder)
            })
        });
    });
    state.on_move_here_clicked(|| {
        act(|ctl| {
            let folder = match ctl.view().pending {
                Some(Pending::MoveTo { picker, .. }) => picker.folder,
                _ => return,
            };
            ctl.move_to(folder);
        });
    });
    state.on_transfer_picked(|target, move_items| transfer_picked(target.as_str(), move_items));
}

/// Wires the admin pages into the window: Admin > Content (asset tags, asset roles, asset access) and Admin > Security (the
/// audit log). Call it once, when the window is built. The controllers are made at session start (`session_started`).
pub fn wire_admin(ui: &AppWindow) {
    let state = ui.global::<AdminPagesState>();
    state.on_tags_opened(|| admin_act(|admin| admin.tags.load()));
    state.on_tag_created(|name, color| {
        admin_act(move |admin| admin.tags.create(name.as_str(), color.as_str()))
    });
    state.on_tag_renamed(|id, name| {
        admin_act(move |admin| admin.tags.rename(id.as_str(), name.as_str()))
    });
    state.on_tag_recolored(|id, color| {
        admin_act(move |admin| admin.tags.recolor(id.as_str(), color.as_str()))
    });
    state.on_tag_moved(|id, step| {
        admin_act(move |admin| admin.tags.move_by(id.as_str(), i64::from(step)))
    });
    state.on_tag_deleted(|id| admin_act(move |admin| admin.tags.delete(id.as_str())));

    state.on_roles_opened(|| admin_act(|admin| admin.roles.load()));
    state.on_role_selected(|id| admin_act(move |admin| admin.roles.select(id.as_str())));
    state.on_role_new_clicked(|| admin_act(|admin| admin.roles.start_new()));
    state.on_role_permission_toggled(|index, on| {
        admin_act(move |admin| admin.roles.set_granted(index.max(0) as usize, on));
    });
    state.on_role_saved(|name| {
        admin_act(move |admin| {
            admin.roles.set_name(name.as_str());
            admin.roles.save();
        });
    });
    state.on_role_reverted(|| admin_act(|admin| admin.roles.revert()));
    state.on_role_deleted(|| admin_act(|admin| admin.roles.delete()));

    state.on_access_opened(access_opened);
    state.on_drive_picked(|id| admin_act(move |admin| admin.assign.select_drive(id.as_str())));
    state.on_assignment_add_clicked(assignment_add_clicked);
    state.on_assignment_role_changed(|employee, role| {
        admin_act(move |admin| admin.assign.set_role(employee.as_str(), role.as_str()));
    });
    state.on_assignment_removed(|employee| {
        admin_act(move |admin| admin.assign.remove(employee.as_str()))
    });

    state.on_audit_opened(|| admin_act(|admin| admin.audit.refresh()));
    state.on_audit_apply(audit_apply);
    state.on_audit_clear(audit_clear);
    state.on_audit_load_more(|| admin_act(|admin| admin.audit.load_more()));
}

/// Drops the page and the services. Replies still in flight are ignored, since their generation is old.
fn reset() {
    ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        let generation = active.generation + 1;
        *active = Active {
            generation,
            ..Active::default()
        };
    });
    SERVICES.with(|cell| *cell.borrow_mut() = None);
}

/// The session ended (sign-out or a user switch): the page and the services go, so nothing is sent with the old token.
pub fn session_ended() {
    reset();
}

/// Starts the session's services: the transport over the signed-in client, and the upload queue, which resumes the uploads
/// the last run left. Called by the session driver when the user signs in. It also drops the last session's page, so
/// nothing from it is sent with this session's token.
pub fn session_started() {
    reset();

    let data = DATA.with(|cell| cell.borrow().clone());
    let source = data.and_then(|data| data.borrow().clone());
    let Some(source) = source else {
        return;
    };
    let token_source = source.clone();
    let transport = Arc::new(SpaceDrive::new(
        source.api(),
        Arc::new(move || token_source.token()),
    ));
    let admin_token = source.clone();
    let admin_transport = Arc::new(SpaceAdminTransport::new(
        source.api(),
        Arc::new(move || admin_token.token()),
    ));
    let admin = WINDOW
        .with(|cell| cell.borrow().clone())
        .map(|weak| admin_services(admin_transport, weak));
    let window = WINDOW.with(|cell| cell.borrow().clone());
    let queue = if UPLOADS_SUPPORTED {
        app_data_folder(APP_FOLDER).and_then(|dir| {
            let weak = window.clone()?;
            let queue = UploadQueue::new(
                transport.clone(),
                dir.join("drive-uploads"),
                uploads_notifier(weak),
            );
            queue.resume_pending();
            Some(queue)
        })
    } else {
        None
    };
    let downloads = DownloadQueue::new(transport.clone(), downloads_notifier(window));
    let search = DriveSearch::new(transport.clone());
    let thumb_transport = transport.clone();
    let thumbs = ThumbQueue::new(Arc::new(
        move |url: String, reply: Box<dyn FnOnce(Result<Vec<u8>, DriveError>) + Send>| {
            thumb_transport.get_bytes(url, reply)
        },
    ));
    SERVICES.with(|cell| {
        *cell.borrow_mut() = Some(Services {
            transport,
            search,
            queue,
            downloads,
            thumbs,
            admin,
        })
    });
}

fn services() -> Option<Services> {
    SERVICES.with(|cell| cell.borrow().clone())
}

fn active_controller() -> Option<DriveController> {
    ACTIVE.with(|cell| cell.borrow().ctl.clone())
}

/// The app-wide drive search (the command palette's drive rows): asks every drive the caller can view for `query`, and runs
/// `done` once with at most `cap` hits. `done` runs on whichever thread answers. Nothing is searched before the session starts.
pub fn search_drives(query: &str, cap: usize, done: impl FnOnce(Vec<SearchHit>) + Send + 'static) {
    match services() {
        Some(services) => services.search.search(query, cap, done),
        None => done(Vec::new()),
    }
}

/// The Assets route of a drive: Personal, Company, or the project the drive's id names. `None` for any other drive, or when
/// the project list does not have that project.
pub fn assets_route_for_drive(drive_id: &str) -> Option<String> {
    if drive_id.starts_with("user:") {
        return Some("/home/assets".to_owned());
    }
    if drive_id == "org:org" {
        return Some("/company/assets".to_owned());
    }
    let id = drive_id.strip_prefix("project:")?;
    let project = projects::list()
        .into_iter()
        .find(|project| project.id == id)?;
    Some(format!("/p/{}/assets", project.key))
}

/// Reveals `item` in drive `drive_id`, in its folder `folder`: the page opens that folder, then selects and inspects the item.
/// Call it after the drive's Assets route is shown. While the page is still loading its drive, the reveal waits for it.
pub fn reveal(drive_id: &str, folder: Option<String>, item: ItemRef) {
    REVEAL.with(|cell| {
        *cell.borrow_mut() = Some(Reveal {
            drive_id: drive_id.to_owned(),
            folder,
            item,
        });
    });
    if let Some(ctl) = active_controller().filter(|ctl| ctl.drive_id() == drive_id)
        && let Some(reveal) = take_reveal(drive_id)
    {
        apply_reveal(&ctl, reveal);
    }
}

/// Takes the pending reveal, when it is for `drive_id`.
fn take_reveal(drive_id: &str) -> Option<Reveal> {
    REVEAL.with(|cell| {
        let mut pending = cell.borrow_mut();
        if pending
            .as_ref()
            .is_some_and(|reveal| reveal.drive_id == drive_id)
        {
            pending.take()
        } else {
            None
        }
    })
}

/// Opens the reveal's folder (which loads the drive), then selects and inspects the item.
fn apply_reveal(ctl: &DriveController, reveal: Reveal) {
    ctl.open_folder(reveal.folder);
    ctl.select(reveal.item.clone());
    ctl.inspect(Some(reveal.item));
}

fn window() -> Option<AppWindow> {
    WINDOW.with(|cell| cell.borrow().as_ref().and_then(|weak| weak.upgrade()))
}

/// Milliseconds since the first call, for the controller's double-click check.
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// Runs `run` with the active controller, if there is one.
fn act(run: impl FnOnce(&DriveController)) {
    if let Some(ctl) = active_controller() {
        run(&ctl);
    }
}

/// The file the inspector shows, when it shows one.
fn inspected_file() -> Option<String> {
    let ctl = active_controller()?;
    match ctl.view().inspector {
        Some(ItemRef::File(id)) => Some(id),
        _ => None,
    }
}

fn set_notice(text: &str) {
    if let Some(ui) = window() {
        ui.global::<AssetsState>().set_notice(text.into());
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Opening a page
// ---------------------------------------------------------------------------------------------------------------------

/// The page at `route` opened (or its route changed). Each open loads the drive afresh.
fn route_opened(route: &str) {
    let Some(scope) = scope_of(route) else {
        return;
    };
    let Some(ui) = window() else {
        return;
    };
    let generation = ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        let generation = active.generation + 1;
        *active = Active {
            generation,
            ..Active::default()
        };
        generation
    });

    let state = ui.global::<AssetsState>();
    state.set_loading(true);
    state.set_error("".into());
    state.set_notice("".into());
    state.set_query("".into());
    state.set_folders(model(Vec::new()));
    state.set_files(model(Vec::new()));
    state.set_inspector_kind("".into());

    let Some(services) = services() else {
        state.set_loading(false);
        state.set_error("Sign in to see Assets.".into());
        return;
    };
    let project_id = match &scope {
        Scope::Project(key) => projects::list()
            .into_iter()
            .find(|project| project.key == *key)
            .map(|project| project.id),
        _ => None,
    };
    if matches!(scope, Scope::Project(_)) && project_id.is_none() {
        state.set_loading(false);
        state.set_error("This project is not in your list.".into());
        return;
    }

    let weak = ui.as_weak();
    services.transport.request(
        "GET",
        "/drives",
        None,
        Box::new(move |result: Result<Value, DriveError>| {
            let listed = result
                .map(|value| drive_pairs(&value))
                .map_err(|error| error.message);
            let _ = slint::invoke_from_event_loop(move || {
                drives_listed(weak, generation, scope, project_id, listed);
            });
        }),
    );
}

/// The drive list arrived (UI thread). Opens the controller for the route's drive and loads it.
fn drives_listed(
    weak: Weak<AppWindow>,
    generation: u64,
    scope: Scope,
    project_id: Option<String>,
    listed: Result<Vec<(String, String)>, String>,
) {
    if ACTIVE.with(|cell| cell.borrow().generation) != generation {
        return;
    }
    let Some(ui) = weak.upgrade() else {
        return;
    };
    let state = ui.global::<AssetsState>();
    let listed = match listed {
        Ok(drives) => drives,
        Err(message) => {
            state.set_loading(false);
            state.set_error(message.into());
            return;
        }
    };
    let ids: Vec<String> = listed.iter().map(|(id, _)| id.clone()).collect();
    let Some(drive) = drive_id_for(&scope, &ids, project_id) else {
        state.set_loading(false);
        state.set_error("This drive is not available to you.".into());
        return;
    };
    let title = listed
        .iter()
        .find(|(id, _)| id == &drive)
        .map(|(_, title)| title.clone())
        .unwrap_or_default();
    let Some(services) = services() else {
        state.set_loading(false);
        return;
    };
    // The thumbnails still waiting are for an older open: they are dropped, and this open's are fetched.
    services.thumbs.set_generation(generation);
    let ctl = DriveController::new(
        services.transport.clone(),
        drive.clone(),
        title,
        changed_notice(weak.clone()),
        services.downloads.clone(),
    );
    ctl.set_public_base(services.transport.public_base());
    if let Some(queue) = &services.queue {
        ctl.set_upload_queue(queue.clone());
    }
    ACTIVE.with(|cell| cell.borrow_mut().ctl = Some(ctl.clone()));
    match take_reveal(&drive) {
        // Opening the folder loads the drive, so the page does not load it a second time.
        Some(reveal) => apply_reveal(&ctl, reveal),
        None => ctl.load(),
    }
    push(&ui);
}

/// The change notice of a controller: it may run on any thread, so it re-reads the window on the UI thread.
fn changed_notice(weak: Weak<AppWindow>) -> Arc<dyn Fn() + Send + Sync> {
    let slot = Arc::new(Mutex::new(weak));
    Arc::new(move || {
        let weak = lock(&slot).clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                push(&ui);
            }
        });
    })
}

/// The upload queue's change notice. The queue may run on any thread, so the change is handled on the UI thread.
fn uploads_notifier(weak: Weak<AppWindow>) -> impl Fn(UploadView) + Send + Sync + 'static {
    let slot = Arc::new(Mutex::new(weak));
    move |view: UploadView| {
        let weak = lock(&slot).clone();
        let _ = slint::invoke_from_event_loop(move || uploads_changed(weak, view));
    }
}

fn uploads_changed(weak: Weak<AppWindow>, view: UploadView) {
    let Some(ui) = weak.upgrade() else {
        return;
    };
    if !view.finished.is_empty() {
        // A finished upload adds a file to the listing.
        act(|ctl| ctl.refresh());
    }
    push_dock(&ui);
}

/// The download queue's change notice. A download may end on any thread, so the dock is drawn on the UI thread.
fn downloads_notifier(weak: Option<Weak<AppWindow>>) -> Arc<dyn Fn() + Send + Sync> {
    let slot = Arc::new(Mutex::new(weak));
    Arc::new(move || {
        let weak = lock(&slot).clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.and_then(|weak| weak.upgrade()) {
                push_dock(&ui);
            }
        });
    })
}

/// Draws the transfers dock from the session's upload and download queues. It shows on every page, so every queue change
/// draws it, not only while the drive page is open.
fn push_dock(ui: &AppWindow) {
    let (view, downloads) = match services() {
        Some(svc) => (
            svc.queue.map(|queue| queue.view()).unwrap_or_default(),
            svc.downloads.items(),
        ),
        None => (UploadView::default(), Vec::new()),
    };
    push_transfers(ui, &view, &downloads);
}

// ---------------------------------------------------------------------------------------------------------------------
// Drawing the window
// ---------------------------------------------------------------------------------------------------------------------

/// Draws the active page into the window. Reads the controller and the queue, so it runs on the UI thread. It does not
/// hold the window state's borrow while it sets the window, since setting a property can run a callback.
fn push(ui: &AppWindow) {
    let snapshot = ACTIVE.with(|cell| {
        let active = cell.borrow();
        active
            .ctl
            .clone()
            .map(|ctl| (ctl, active.thumbs.clone(), active.platform_notice.clone()))
    });
    let Some((ctl, thumbs, platform_notice)) = snapshot else {
        return;
    };
    let view = ctl.view();
    let drive = view.drive_id.clone();
    let (reset_dialog, reset_inspector) = ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        let dialog = dialog_key(&view.pending);
        let inspector = inspector_key(&view);
        let reset = (
            active.dialog_key != dialog,
            active.inspector_key != inspector,
        );
        active.dialog_key = dialog;
        active.inspector_key = inspector;
        reset
    });

    let icons = ui.global::<Icons>();
    let state = ui.global::<AssetsState>();
    let error = if view.error.is_empty() {
        platform_notice
    } else {
        view.error.clone()
    };
    state.set_loading(view.loading);
    state.set_error(error.into());
    state.set_notice(view.notice.clone().into());
    state.set_crumbs(model(crumb_rows(&view.path)));
    state.set_tags(model(tag_rows(&view)));
    state.set_type_index(type_index(view.type_filter));
    state.set_sort_index(sort_index(view.sort));
    state.set_sort_desc(view.sort_desc);
    state.set_grid_view(view.view_mode == ViewMode::Grid);
    state.set_trash_view(view.trash);

    let permissions = &view.permissions;
    state.set_can_view(permissions.can_view());
    state.set_can_upload(permissions.can_upload());
    state.set_can_new_folder(permissions.can_folder_create());
    state.set_can_download(permissions.can_download());
    state.set_can_rename(permissions.can_rename());
    state.set_can_move(permissions.can_move());
    state.set_can_copy_out(permissions.can_copy_out());
    state.set_can_tag(permissions.can_tag());
    state.set_can_trash(permissions.can_trash());
    state.set_can_restore(permissions.can_restore());
    state.set_can_purge(permissions.can_purge());
    state.set_can_public_link(permissions.can_public_link());
    state.set_transfer_can_move(kind_of(&drive) == Kind::Org);

    state.set_usage(view.usage as f32);
    state.set_limit(view.limit as f32);
    state.set_usage_text(size_text(view.usage).into());
    state.set_limit_text(size_text(view.limit).into());

    state.set_folders(model(
        view.folders
            .iter()
            .map(|row| folder_item(&row.folder, row.selected))
            .collect(),
    ));
    state.set_files(model(
        view.files
            .iter()
            .map(|row| file_item(row, &thumbs, &icons))
            .collect(),
    ));
    state.set_table_rows(model(table_rows(&view)));
    state.set_tree_rows(model(tree_rows(&view, &icons)));
    state.set_tree_selected(tree_selected(&view));
    state.set_table_icons(model(table_icons(&view, &icons)));
    state.set_table_drop_targets(model(table_drop_targets(&view)));
    push_dock(ui);

    apply_dialog(ui, &view, reset_dialog);

    let public_url = match &view.inspector {
        Some(ItemRef::File(id))
            if view
                .files
                .iter()
                .any(|row| row.file.id == *id && row.file.public) =>
        {
            ctl.public_url(id)
        }
        _ => None,
    };
    apply_inspector(ui, &view, &thumbs, &icons, public_url, reset_inspector);

    // The references of the inspected file, once per file. The controller's refs call sets `refs_for` first, so the
    // next draw does not ask again.
    if let Some(ItemRef::File(id)) = &view.inspector
        && view.permissions.can_view()
        && view.refs_for.as_deref() != Some(id.as_str())
    {
        ctl.refs(id);
    }
}

/// The grid or list shows files `first..=last` (indices into the listing's files). Asks for the thumbnails of those.
fn visible_range_changed(first: i32, last: i32) {
    let Some(ctl) = active_controller() else {
        return;
    };
    let view = ctl.view();
    let from = first.max(0) as usize;
    let to = (last.max(-1) + 1).max(0) as usize;
    let ids: Vec<String> = view
        .files
        .iter()
        .skip(from)
        .take(to.saturating_sub(from))
        .filter(|row| row.file.has_thumb || row.file.mime.starts_with("image/"))
        .map(|row| row.file.id.clone())
        .collect();
    request_thumbs(&ctl, &ids);
}

/// The thumbnails of the files `ids` that are not asked for yet. Asked means loading, loaded or failed, so each is asked
/// once. When the cache is over [`THUMB_CACHE`], the thumbnails not in `ids` are dropped first (and may be asked again).
fn request_thumbs(ctl: &DriveController, ids: &[String]) {
    let wanted: Vec<String> = ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        if active.thumbs.len() > THUMB_CACHE {
            let on_screen: HashSet<&str> = ids.iter().map(String::as_str).collect();
            let dropped: Vec<String> = active
                .thumbs
                .keys()
                .filter(|id| !on_screen.contains(id.as_str()))
                .cloned()
                .collect();
            for id in dropped {
                active.thumbs.remove(&id);
                active.thumbs_asked.remove(&id);
            }
        }
        let mut out = Vec::new();
        for id in ids {
            let failures = active.thumb_failures.get(id).copied().unwrap_or(0);
            if active.thumbs.contains_key(id) || failures >= THUMB_TRIES {
                continue;
            }
            if active.thumbs_asked.insert(id.clone()) {
                out.push(id.clone());
            }
        }
        out
    });
    if wanted.is_empty() {
        return;
    }
    let Some(services) = services() else {
        return;
    };
    let generation = ACTIVE.with(|cell| cell.borrow().generation);
    // The controller is read before the window state is borrowed (it may report a failure through the change callback).
    let mut jobs = Vec::new();
    for file_id in wanted {
        match ctl.thumb_url(&file_id) {
            Some(url) => jobs.push(thumb_job(generation, file_id, url)),
            // No thumbnail on the server yet: make one from the original, when this app can (see the controller).
            None if ctl.thumb_backfill_wanted(&file_id) => {
                spawn_backfill(ctl.clone(), file_id, generation);
            }
            None => {}
        }
    }
    services.thumbs.push(jobs);
}

/// The fetch of thumbnail `file_id` at `url`, asked in `generation`. The bytes are decoded where they arrive, and the
/// picture is shown on the UI thread.
fn thumb_job(generation: u64, file_id: String, url: String) -> ThumbJob {
    ThumbJob {
        generation,
        url,
        done: Box::new(move |result: Result<Vec<u8>, DriveError>| {
            let decoded = result
                .map_err(|error| error.message)
                .and_then(|bytes| decode_picture(&bytes).map_err(|error| error.to_string()));
            let _ = slint::invoke_from_event_loop(move || {
                thumb_loaded(generation, file_id, decoded);
            });
        }),
    }
}

/// Makes a missing thumbnail on a worker thread, then asks for it again on the UI thread.
fn spawn_backfill(ctl: DriveController, file_id: String, generation: u64) {
    std::thread::spawn(move || {
        let result = ctl.backfill_thumb(&file_id);
        let _ = slint::invoke_from_event_loop(move || {
            thumb_backfilled(generation, file_id, result.err());
        });
    });
}

/// A backfill finished (UI thread). On success the thumbnail is fetched now; on failure the file is unasked, so the next
/// visible-range change tries again (the controller stops after its own cap).
fn thumb_backfilled(generation: u64, file_id: String, error: Option<String>) {
    let Some(ctl) = active_controller() else {
        return;
    };
    let current = ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        if active.generation != generation {
            return false;
        }
        active.thumbs_asked.remove(&file_id);
        true
    });
    if current && error.is_none() {
        request_thumbs(&ctl, &[file_id]);
    }
}

/// A thumbnail arrived (UI thread). It is kept for the open it was asked in, and the rows are drawn again. A failed fetch
/// is unasked and counted, so it is tried again on a later visible-range change, up to [`THUMB_TRIES`] times.
fn thumb_loaded(
    generation: u64,
    file_id: String,
    decoded: Result<SharedPixelBuffer<Rgba8Pixel>, String>,
) {
    let current = ACTIVE.with(|cell| {
        let mut active = cell.borrow_mut();
        if active.generation != generation {
            return false;
        }
        match decoded {
            Ok(buffer) => {
                active.thumbs.insert(file_id, buffer);
                true
            }
            Err(_) => {
                active.thumbs_asked.remove(&file_id);
                *active.thumb_failures.entry(file_id).or_insert(0) += 1;
                false
            }
        }
    });
    if current && let Some(ui) = window() {
        push(&ui);
    }
}

/// The key of the dialog that is open, or `None`. A new key resets the dialog's text.
fn dialog_key(pending: &Option<Pending>) -> Option<String> {
    match pending {
        None => None,
        Some(Pending::NewFolder { .. }) => Some("new-folder".to_owned()),
        Some(Pending::Rename { item }) => Some(format!("rename:{}", item.id())),
        Some(Pending::RenameConflict { attempted, .. }) => Some(format!("conflict:{attempted}")),
        Some(Pending::ConfirmTrashReferenced { .. }) => Some("confirm-trash".to_owned()),
        Some(Pending::ConfirmPurge { .. }) => Some("confirm-purge".to_owned()),
        Some(Pending::MoveTo { .. }) => Some("move-to".to_owned()),
        Some(Pending::Transfer { mode, .. }) => Some(format!("transfer:{}", mode.as_str())),
    }
}

/// The key of the inspected item, or `None`. A new key resets the tag draft.
fn inspector_key(view: &DriveView) -> Option<String> {
    match &view.inspector {
        None => None,
        Some(ItemRef::Folder(id)) => Some(format!("folder:{id}")),
        Some(ItemRef::File(id)) => Some(format!("file:{id}")),
    }
}

fn apply_dialog(ui: &AppWindow, view: &DriveView, reset: bool) {
    let state = ui.global::<AssetsState>();
    let mut kind = DrivePendingKind::None;
    let mut item_count = 0;
    let mut attempted = String::new();
    let mut suggestion = String::new();
    let mut draft: Option<String> = None;
    let mut dialog_refs = Vec::new();
    let mut picker_crumbs = Vec::new();
    let mut picker_folders = Vec::new();
    let mut picker_folder = String::new();
    let mut picker_loading = false;
    let mut targets = Vec::new();
    let mut targets_loading = false;

    match &view.pending {
        None => {}
        Some(Pending::NewFolder { .. }) => {
            kind = DrivePendingKind::NewFolder;
            draft = Some(String::new());
        }
        Some(Pending::Rename { item }) => {
            kind = DrivePendingKind::Rename;
            draft = Some(name_of(view, item));
        }
        Some(Pending::RenameConflict {
            attempted: name,
            suggestion: offered,
            ..
        }) => {
            kind = DrivePendingKind::NameConflict;
            attempted = name.clone();
            suggestion = offered.clone().unwrap_or_default();
            draft = Some(name.clone());
        }
        Some(Pending::ConfirmTrashReferenced { items, refs, .. }) => {
            kind = DrivePendingKind::ConfirmTrashReferenced;
            item_count = items.len() as i32;
            dialog_refs = ref_rows(refs);
        }
        Some(Pending::ConfirmPurge { items }) => {
            kind = DrivePendingKind::ConfirmPurge;
            item_count = items.len() as i32;
        }
        Some(Pending::MoveTo { items, picker }) => {
            kind = DrivePendingKind::MoveTo;
            item_count = items.len() as i32;
            picker_crumbs = crumb_rows(&picker.path);
            picker_folders = picker
                .folders
                .iter()
                .map(|folder| folder_item(folder, false))
                .collect();
            picker_folder = picker.folder.clone().unwrap_or_default();
            picker_loading = picker.loading;
        }
        Some(Pending::Transfer {
            mode,
            items,
            targets: offered,
            loading,
        }) => {
            kind = DrivePendingKind::Transfer;
            item_count = items.len() as i32;
            // Only the targets the server allows for this drive and mode (the server checks again).
            targets = offered
                .iter()
                .filter(|target| transfer_allowed(&view.drive_id, &target.id, *mode))
                .map(|target| DriveTargetOption {
                    id: target.id.clone().into(),
                    title: target.title.clone().into(),
                })
                .collect();
            targets_loading = *loading;
        }
    }

    if reset && let Some(text) = draft {
        state.set_name_draft(text.into());
    }
    state.set_pending(kind);
    state.set_item_count(item_count);
    state.set_attempted_name(attempted.into());
    state.set_suggestion(suggestion.into());
    state.set_dialog_refs(model(dialog_refs));
    state.set_picker_crumbs(model(picker_crumbs));
    state.set_picker_folders(model(picker_folders));
    state.set_picker_folder(picker_folder.into());
    state.set_picker_loading(picker_loading);
    state.set_targets(model(targets));
    state.set_targets_loading(targets_loading);
    state.set_dialog_busy(false);
}

fn apply_inspector(
    ui: &AppWindow,
    view: &DriveView,
    thumbs: &Thumbs,
    icons: &Icons<'_>,
    public_url: Option<String>,
    reset: bool,
) {
    let state = ui.global::<AssetsState>();
    let mut kind = "";
    let mut name = String::new();
    let mut icon = Image::default();
    let mut thumb = Image::default();
    let mut has_thumb = false;
    let mut size = String::new();
    let mut date = String::new();
    let mut location = String::new();
    let mut public = false;
    let mut tags_text = String::new();
    let mut tag_draft = String::new();
    let mut refs = Vec::new();

    match &view.inspector {
        None => {}
        Some(ItemRef::Folder(id)) => {
            if let Some(row) = view.folders.iter().find(|row| row.folder.id == *id) {
                kind = "folder";
                name = row.folder.name.clone();
                date = date_text(row.folder.created_at);
                location = row.folder.path.clone().unwrap_or_default();
                icon = icons.get_folder();
            }
        }
        Some(ItemRef::File(id)) => {
            if let Some(row) = view.files.iter().find(|row| row.file.id == *id) {
                let file = &row.file;
                kind = "file";
                name = file.name.clone();
                icon = kind_icon(icons, &file.mime);
                if let Some(buffer) = thumbs.get(&file.id) {
                    thumb = picture(buffer);
                    has_thumb = true;
                }
                size = size_text(file.size);
                date = date_text(file.updated_at);
                location = file.path.clone().unwrap_or_default();
                public = file.public;
                tags_text = row.tags.join(", ");
                tag_draft = row.tags.join(", ");
                if view.refs_for.as_deref() == Some(id.as_str()) {
                    refs = ref_rows(&view.refs);
                }
            }
        }
    }

    state.set_inspector_kind(kind.into());
    state.set_inspector_name(name.into());
    state.set_inspector_icon(icon);
    state.set_inspector_thumb(thumb);
    state.set_inspector_has_thumb(has_thumb);
    state.set_inspector_size_text(size.into());
    state.set_inspector_date_text(date.into());
    state.set_inspector_location_text(location.into());
    state.set_inspector_public(public);
    state.set_inspector_public_url(public_url.unwrap_or_default().into());
    state.set_inspector_tags_text(tags_text.into());
    if reset {
        state.set_inspector_tag_draft(tag_draft.into());
    }
    state.set_inspector_refs(model(refs));
    state.set_inspector_busy(false);
}

// ---------------------------------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------------------------------

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn folder_item(folder: &drive_ui::DriveFolder, selected: bool) -> DriveFolderItem {
    DriveFolderItem {
        id: folder.id.clone().into(),
        name: folder.name.clone().into(),
        date_text: date_text(folder.created_at).into(),
        selected,
    }
}

/// The folder tree's rows. The drive root has the empty id.
fn tree_rows(view: &DriveView, icons: &Icons<'_>) -> Vec<TreeRow> {
    let folder_icon = icons.get_folder();
    let mut stack: Vec<i32> = Vec::new();
    view.tree
        .iter()
        .enumerate()
        .map(|(index, row)| {
            stack.truncate(row.depth);
            let parent_row = stack.last().copied().unwrap_or(-1);
            stack.push(index as i32);
            TreeRow {
                label: row.name.clone().into(),
                icon: folder_icon.clone(),
                depth: row.depth as i32,
                expanded: row.expanded,
                has_children: row.has_children,
                parent_row,
                node: index as i32,
                key: row.folder.clone().unwrap_or_default().into(),
            }
        })
        .collect()
}

/// The index of the open folder's row in [`tree_rows`], or -1 when no row is open.
fn tree_selected(view: &DriveView) -> i32 {
    view.tree
        .iter()
        .position(|row| row.selected)
        .map_or(-1, |index| index as i32)
}

/// The list view's rows: a row per folder, then a row per file, in the order the grid's cards use. The cells are name,
/// size, modified and type.
fn table_rows(view: &DriveView) -> Vec<TableRow> {
    let folders = view.folders.iter().map(|row| {
        let cells: Vec<SharedString> = vec![
            row.folder.name.clone().into(),
            SharedString::new(),
            date_text(row.folder.created_at).into(),
            "Folder".into(),
        ];
        TableRow {
            cells: model(cells),
            selected: row.selected,
            indent: 0,
            expandable: false,
            expanded: false,
        }
    });
    let files = view.files.iter().map(|row| {
        let cells: Vec<SharedString> = vec![
            row.file.name.clone().into(),
            size_text(row.file.size).into(),
            date_text(row.file.updated_at).into(),
            drive_ui::file_type_label(&row.file.name).into(),
        ];
        TableRow {
            cells: model(cells),
            selected: row.selected,
            indent: 0,
            expandable: false,
            expanded: false,
        }
    });
    folders.chain(files).collect()
}

/// The list view's leading icon per row, in the order of [`table_rows`]: the folder glyph, or the kind glyph of a file.
fn table_icons(view: &DriveView, icons: &Icons<'_>) -> Vec<Image> {
    view.folders
        .iter()
        .map(|_| icons.get_folder())
        .chain(
            view.files
                .iter()
                .map(|row| kind_icon(icons, &row.file.mime)),
        )
        .collect()
}

/// Which list rows accept a drop, in the order of [`table_rows`]: the folder rows.
fn table_drop_targets(view: &DriveView) -> Vec<bool> {
    view.folders
        .iter()
        .map(|_| true)
        .chain(view.files.iter().map(|_| false))
        .collect()
}

fn file_item(row: &FileRow, thumbs: &Thumbs, icons: &Icons<'_>) -> DriveFileItem {
    let file = &row.file;
    let thumb = thumbs.get(&file.id);
    DriveFileItem {
        id: file.id.clone().into(),
        name: file.name.clone().into(),
        size_text: size_text(file.size).into(),
        date_text: date_text(file.updated_at).into(),
        icon: kind_icon(icons, &file.mime),
        thumbnail: thumb.map(picture).unwrap_or_default(),
        has_thumb: thumb.is_some(),
        selected: row.selected,
        is_public: file.public,
        tags_text: row.tags.join(", ").into(),
        pending: file.upload_state == "pending",
    }
}

/// The kind glyph of a file with no thumbnail, by its mime group.
fn kind_icon(icons: &Icons<'_>, mime: &str) -> Image {
    match TypeFilter::of_mime(mime) {
        TypeFilter::Images => icons.get_image(),
        TypeFilter::Videos => icons.get_film(),
        TypeFilter::Audio => icons.get_music(),
        TypeFilter::Archives => icons.get_archive(),
        _ => icons.get_file_text(),
    }
}

fn crumb_rows(path: &[PathCrumb]) -> Vec<DriveCrumb> {
    path.iter()
        .map(|crumb| DriveCrumb {
            id: crumb.id.clone().unwrap_or_default().into(),
            name: crumb.name.clone().into(),
        })
        .collect()
}

fn ref_rows(refs: &[DriveRef]) -> Vec<DriveRefItem> {
    refs.iter()
        .map(|item| DriveRefItem {
            source_id: item.source_id.clone().into(),
            source_kind: item.source_kind.clone().into(),
            source_title: item.source_title.clone().into(),
            created_text: date_text(item.created_at).into(),
        })
        .collect()
}

/// The tag pills: "All tags", then each tag of the drive (or of the listing, when the drive has none listed).
fn tag_rows(view: &DriveView) -> Vec<DriveTagOption> {
    let mut tags: Vec<String> = view.available_tags.clone();
    if tags.is_empty() {
        tags = view
            .files
            .iter()
            .flat_map(|row| row.tags.iter().cloned())
            .collect();
    }
    tags.sort();
    tags.dedup();
    let mut rows = vec![DriveTagOption {
        value: "".into(),
        label: "All tags".into(),
        selected: view.tag_filter.is_none(),
    }];
    for tag in tags {
        rows.push(DriveTagOption {
            selected: view.tag_filter.as_deref() == Some(tag.as_str()),
            value: tag.clone().into(),
            label: tag.into(),
        });
    }
    rows
}

/// Draws the transfers dock: every upload in the queue, then the downloads in flight. Finished uploads and downloads have
/// already left their queues. The header's counts and progress cover the active uploads.
fn push_transfers(ui: &AppWindow, view: &UploadView, downloads: &[DownloadItem]) {
    let transfers = ui.global::<TransfersState>();
    let active: Vec<&UploadItem> = view
        .items
        .iter()
        .filter(|item| item.state.is_active())
        .collect();
    let sent: u64 = active.iter().map(|item| item.bytes_sent).sum();
    let size: u64 = active.iter().map(|item| item.size).sum();
    let progress = if size == 0 {
        0.0
    } else {
        (sent as f64 / size as f64).min(1.0) as f32
    };
    let rows: Vec<DriveUploadItem> = view
        .items
        .iter()
        .map(upload_row)
        .chain(downloads.iter().map(download_row))
        .collect();
    transfers.set_upload_count(active.len() as i32);
    transfers.set_download_count(downloads.len() as i32);
    transfers.set_progress(progress);
    transfers.set_uploads(model(rows));
}

fn upload_row(item: &UploadItem) -> DriveUploadItem {
    let (state_text, suggested) = match &item.state {
        UploadState::Queued => ("Queued".to_owned(), String::new()),
        UploadState::Uploading => ("Uploading".to_owned(), String::new()),
        UploadState::Paused => ("Paused".to_owned(), String::new()),
        UploadState::Failed(message) => (message.clone(), String::new()),
        UploadState::NameConflict { suggestion } => (
            "Name already taken".to_owned(),
            suggestion.clone().unwrap_or_default(),
        ),
        UploadState::Done => ("Done".to_owned(), String::new()),
    };
    let progress = if item.size == 0 {
        0.0
    } else {
        (item.bytes_sent as f64 / item.size as f64).min(1.0) as f32
    };
    DriveUploadItem {
        id: item.id.to_string().into(),
        name: item.name.clone().into(),
        progress,
        state_text: state_text.into(),
        paused: item.state == UploadState::Paused,
        active: item.state.is_active(),
        failed: matches!(item.state, UploadState::Failed(_)),
        suggested_name: suggested.into(),
        downloading: false,
    }
}

/// A download in flight, as a transfers row. Downloads have no actions, so the id is only a key.
fn download_row(item: &DownloadItem) -> DriveUploadItem {
    let progress = if item.total == 0 {
        0.0
    } else {
        (item.received as f64 / item.total as f64).min(1.0) as f32
    };
    DriveUploadItem {
        id: format!("download-{}", item.id).into(),
        name: item.name.clone().into(),
        progress,
        state_text: "Downloading".into(),
        paused: false,
        active: false,
        failed: false,
        suggested_name: "".into(),
        downloading: true,
    }
}

fn name_of(view: &DriveView, item: &ItemRef) -> String {
    let found = match item {
        ItemRef::Folder(id) => view
            .folders
            .iter()
            .find(|row| row.folder.id == *id)
            .map(|row| row.folder.name.clone()),
        ItemRef::File(id) => view
            .files
            .iter()
            .find(|row| row.file.id == *id)
            .map(|row| row.file.name.clone()),
    };
    found.unwrap_or_default()
}

fn type_index(filter: TypeFilter) -> i32 {
    match filter {
        TypeFilter::All => 0,
        TypeFilter::Images => 1,
        TypeFilter::Videos => 2,
        TypeFilter::Audio => 3,
        TypeFilter::Documents => 4,
        TypeFilter::Archives => 5,
        TypeFilter::Other => 6,
    }
}

fn type_of_index(index: i32) -> TypeFilter {
    match index {
        1 => TypeFilter::Images,
        2 => TypeFilter::Videos,
        3 => TypeFilter::Audio,
        4 => TypeFilter::Documents,
        5 => TypeFilter::Archives,
        6 => TypeFilter::Other,
        _ => TypeFilter::All,
    }
}

fn sort_index(key: SortKey) -> i32 {
    match key {
        SortKey::Name => 0,
        SortKey::Size => 1,
        SortKey::Date => 2,
    }
}

fn sort_of_index(index: i32) -> SortKey {
    match index {
        1 => SortKey::Size,
        2 => SortKey::Date,
        _ => SortKey::Name,
    }
}

/// A byte count as text: `512 B`, `1.5 KB`, `3.0 GB`.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A timestamp in milliseconds since the Unix epoch, as `YYYY-MM-DD` (UTC). Empty for zero or a bad value.
pub fn date_text(millis: f64) -> String {
    if !(millis.is_finite() && millis > 0.0) {
        return String::new();
    }
    let days = (millis / 86_400_000.0).floor() as i64;
    Date::new(1970, 1, 1)
        .map(|epoch| dates::iso(epoch.add_days(days)))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------------
// Callbacks (UI thread)
// ---------------------------------------------------------------------------------------------------------------------

fn crumb_picked(id: &str) {
    act(|ctl| {
        let view = ctl.view();
        if let Some(index) = view
            .path
            .iter()
            .position(|crumb| crumb.id.as_deref().unwrap_or("") == id)
        {
            ctl.crumb(index);
        }
    });
}

/// The search text changed. The search waits for a pause in typing, so each keystroke does not reach the server.
fn search_changed(query: String) {
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, SEARCH_DELAY, move || {
        act(|ctl| ctl.search(&query));
    });
    // Replacing the timer drops the one before it, which cancels that search.
    SEARCH.with(|cell| *cell.borrow_mut() = Some(timer));
}

fn sort_picked(index: i32) {
    let key = sort_of_index(index);
    act(|ctl| {
        let view = ctl.view();
        // The key that is already the sort flips its direction. Another key sorts ascending.
        let descending = view.sort == key && !view.sort_desc;
        ctl.set_sort(key, descending);
    });
}

fn item_ref(kind: &str, id: &str) -> Option<ItemRef> {
    match kind {
        "folder" => Some(ItemRef::Folder(id.to_owned())),
        "file" => Some(ItemRef::File(id.to_owned())),
        _ => None,
    }
}

fn item_clicked(kind: &str, id: &str, ctrl_held: bool, shift_held: bool) {
    let Some(item) = item_ref(kind, id) else {
        return;
    };
    // Double clicks are detected by the controller: each click rebuilds the cells, which drops the toolkit's state.
    let double = !ctrl_held
        && !shift_held
        && active_controller().is_some_and(|ctl| ctl.register_click(&item, now_ms()));
    if double {
        item_action("open", kind, id);
        return;
    }
    act(|ctl| {
        if shift_held {
            ctl.range_select(item);
        } else if ctrl_held {
            ctl.toggle(item);
        } else {
            ctl.select(item.clone());
            ctl.inspect(Some(item));
        }
    });
}

/// A context-menu action, or a double click (`open`), on one item. An action on an item that is not selected selects it
/// first, so the controller acts on that item.
fn item_action(action: &str, kind: &str, id: &str) {
    let Some(item) = item_ref(kind, id) else {
        return;
    };
    act(|ctl| match action {
        "open" => match &item {
            ItemRef::Folder(folder) => ctl.open_folder(Some(folder.clone())),
            ItemRef::File(_) => open_file(ctl, id),
        },
        "download" => download_to(ctl, download_targets(ctl, &item)),
        "rename" => ctl.open_rename(item.clone()),
        "move" => {
            ctl.select(item.clone());
            ctl.open_move_to();
        }
        "copy" => {
            ctl.select(item.clone());
            ctl.open_transfer(TransferMode::Copy);
        }
        "tags" | "public-link" => ctl.inspect(Some(item.clone())),
        "trash" => {
            ctl.select(item.clone());
            ctl.trash(false);
        }
        "restore" => {
            ctl.select(item.clone());
            ctl.restore();
        }
        "purge" => {
            ctl.select(item.clone());
            ctl.purge();
        }
        _ => {}
    });
}

/// Where files opened from the drive are kept: `<temp>/rimelight-space/drive-open`.
fn open_cache_root() -> PathBuf {
    std::env::temp_dir().join("rimelight-space")
}

/// Opens file `id` with the system's default program, after downloading it to the cache. The opener runs on the worker
/// that finishes the download; a failure already shows on the page.
fn open_file(ctl: &DriveController, id: &str) {
    ctl.open(id, open_cache_root(), |result| {
        if let Ok(path) = result
            && !open_path(&path)
        {
            let _ = slint::invoke_from_event_loop(|| set_notice(NO_OPENER));
        }
    });
}

/// The items a download acts on: the selection when the item is part of it, otherwise the item alone.
fn download_targets(ctl: &DriveController, item: &ItemRef) -> Vec<ItemRef> {
    let view = ctl.view();
    if view.selection.contains(item) {
        view.selection
    } else {
        vec![item.clone()]
    }
}

/// Downloads `items` to a place the person picks: one file gets a save dialog, anything else (several items, or a folder)
/// gets a folder picker and lands in that folder.
fn download_to(ctl: &DriveController, items: Vec<ItemRef>) {
    if !PICKER_SUPPORTED {
        ACTIVE.with(|cell| cell.borrow_mut().platform_notice = NO_DOWNLOAD_PICKER.to_owned());
        if let Some(ui) = window() {
            push(&ui);
        }
        return;
    }
    let view = ctl.view();
    if !view.permissions.can_download() {
        return;
    }
    let single = match items.as_slice() {
        [ItemRef::File(id)] => Some(id.clone()),
        _ => None,
    };
    match single {
        Some(id) => {
            let name = items
                .first()
                .map(|item| name_of(&view, item))
                .unwrap_or_default();
            let Some(path) = pick_save_path(&name) else {
                return;
            };
            ctl.download(&id, path, |_| {});
        }
        None => {
            let Some(dir) = pick_folder_path() else {
                return;
            };
            ctl.download_items(items, dir);
        }
    }
}

/// The save dialog of a single download, starting at `name`. None when the person cancels.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn pick_save_path(name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Save file")
        .set_file_name(name)
        .save_file()
}

/// The folder picker of a multi-item or folder download. None when the person cancels.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn pick_folder_path() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose a folder")
        .pick_folder()
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn pick_save_path(_name: &str) -> Option<PathBuf> {
    None
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn pick_folder_path() -> Option<PathBuf> {
    None
}

/// Files are dragged over the window while the Assets page is shown: the drop overlay shows, or hides.
pub fn drop_hover(active: bool) {
    if let Some(ui) = window() {
        ui.global::<AssetsState>().set_drop_hover(active);
    }
}

/// A file was dropped on the window while the Assets page is shown. Winit sends one event per file, so the paths are
/// gathered for a moment and uploaded as one batch into the open folder (folders included, their trees recreated).
pub fn files_dropped(path: PathBuf) {
    thread_local! {
        static PENDING_DROP: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }
    drop_hover(false);
    let first = PENDING_DROP.with(|pending| {
        let mut pending = pending.borrow_mut();
        pending.push(path);
        pending.len() == 1
    });
    if first {
        Timer::single_shot(Duration::from_millis(100), || {
            let paths = PENDING_DROP.with(|pending| std::mem::take(&mut *pending.borrow_mut()));
            act(move |ctl| ctl.upload_paths(paths));
        });
    }
}

/// Dropping an item on a folder moves it there, as the move dialog would.
fn item_dropped(kind: &str, id: &str, target: &str) {
    let Some(item) = item_ref(kind, id) else {
        return;
    };
    let target = target.to_owned();
    act(move |ctl| {
        ctl.select(item);
        ctl.open_move_to();
        ctl.move_to(Some(target));
    });
}

fn dialog_submitted(name: &str) {
    act(|ctl| match ctl.view().pending {
        Some(Pending::NewFolder { .. }) => ctl.new_folder(name),
        Some(Pending::Rename { item }) => ctl.rename(item, name),
        Some(Pending::RenameConflict { .. }) => ctl.resolve_conflict(name),
        _ => {}
    });
}

fn transfer_picked(target: &str, move_items: bool) {
    let mode = if move_items {
        TransferMode::Move
    } else {
        TransferMode::Copy
    };
    act(|ctl| {
        if transfer_allowed(&ctl.drive_id(), target, mode) {
            ctl.transfer(target, mode);
        }
    });
}

fn copy_link() {
    let Some(id) = inspected_file() else {
        return;
    };
    let Some(ctl) = active_controller() else {
        return;
    };
    let Some(url) = ctl.public_url(&id) else {
        return;
    };
    if let Some(ui) = window() {
        clipboard::write_link(&ui, &url, |_copied| {});
    }
}

fn upload_action(id: &str, run: impl FnOnce(&UploadQueue, u64)) {
    let Ok(id) = id.parse::<u64>() else {
        return;
    };
    if let Some(queue) = services().and_then(|svc| svc.queue) {
        run(&queue, id);
    }
}

/// The Upload folder button: the folder picked is uploaded into the folder on screen, as a folder of its own name.
fn upload_folder_clicked() {
    if !PICKER_SUPPORTED {
        ACTIVE.with(|cell| cell.borrow_mut().platform_notice = NO_PICKER.to_owned());
        if let Some(ui) = window() {
            push(&ui);
        }
        return;
    }
    let Some(dir) = rimelight_platform::pick_folder() else {
        return;
    };
    act(move |ctl| ctl.upload_paths(vec![dir]));
}

/// The picker of the Upload button: every file it picks joins the queue, into the folder on screen.
fn upload_clicked() {
    let Some(ctl) = active_controller() else {
        return;
    };
    if !PICKER_SUPPORTED {
        ACTIVE.with(|cell| cell.borrow_mut().platform_notice = NO_PICKER.to_owned());
        if let Some(ui) = window() {
            push(&ui);
        }
        return;
    }
    let view = ctl.view();
    if !view.permissions.can_upload() {
        return;
    }
    let Some(queue) = services().and_then(|svc| svc.queue) else {
        return;
    };
    for path in pick_files() {
        queue.enqueue(view.drive_id.clone(), view.folder.clone(), path);
    }
}

/// The quick action's New Asset: the files the picker returns join the upload queue, in the root of the user's personal drive.
/// The drive id comes from the drive list, so the picked files wait for that answer. The caller opens Assets after.
pub fn new_asset_picked() {
    if !PICKER_SUPPORTED {
        return;
    }
    let paths = pick_files();
    if paths.is_empty() {
        return;
    }
    let Some(services) = services() else {
        return;
    };
    let Some(queue) = services.queue.clone() else {
        return;
    };
    services.transport.request(
        "GET",
        "/drives",
        None,
        Box::new(move |result: Result<Value, DriveError>| {
            let Ok(value) = result else {
                return;
            };
            let Some(drive) = listed_drive_ids(&value)
                .into_iter()
                .find(|id| id.starts_with("user:"))
            else {
                return;
            };
            for path in paths {
                queue.enqueue(drive.clone(), None, path);
            }
        }),
    );
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn pick_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose files to upload")
        .pick_files()
        .unwrap_or_default()
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn pick_files() -> Vec<PathBuf> {
    Vec::new()
}

/// Opens a downloaded file with the system's default program. `false` where this build cannot open one.
#[cfg(all(
    not(target_arch = "wasm32"),
    not(target_os = "android"),
    not(target_os = "ios")
))]
fn open_path(path: &std::path::Path) -> bool {
    open::that(path).is_ok()
}

#[cfg(not(all(
    not(target_arch = "wasm32"),
    not(target_os = "android"),
    not(target_os = "ios")
)))]
fn open_path(_path: &std::path::Path) -> bool {
    false
}

// ---------------------------------------------------------------------------------------------------------------------
// Admin pages (Admin > Content: asset tags, roles and access; Admin > Security: the audit log)
// ---------------------------------------------------------------------------------------------------------------------

/// Builds the admin controllers over `transport`. Their change notice re-draws the admin pages on the UI thread.
fn admin_services(transport: Arc<SpaceAdminTransport>, weak: Weak<AppWindow>) -> AdminServices {
    let notice = admin_notice(weak);
    let drive: Arc<dyn DriveTransport> = transport.clone();
    let audit: Arc<dyn audit_ui::AuditTransport> = transport.clone();
    AdminServices {
        tags: TagsAdmin::new(drive.clone(), ADMIN_TAGS, notice.clone()),
        roles: RolesAdmin::new(drive.clone(), ADMIN_ROLES, notice.clone()),
        assign: AssignmentsAdmin::new(drive, ADMIN_ASSIGNMENTS, notice.clone()),
        audit: AuditController::new(audit, ADMIN_AUDIT, notice),
        transport,
    }
}

/// The admin controllers' change notice: it may run on any thread, so it re-draws the admin pages on the UI thread.
fn admin_notice(weak: Weak<AppWindow>) -> Arc<dyn Fn() + Send + Sync> {
    let slot = Arc::new(Mutex::new(weak));
    Arc::new(move || {
        let weak = lock(&slot).clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                push_admin(&ui);
            }
        });
    })
}

/// Runs `run` with the session's admin controllers, if there are any.
fn admin_act(run: impl FnOnce(&AdminServices)) {
    if let Some(admin) = services().and_then(|svc| svc.admin) {
        run(&admin);
    }
}

/// The window, as a weak handle, for a reply that arrives on another thread.
fn window_weak() -> Option<Weak<AppWindow>> {
    WINDOW.with(|cell| cell.borrow().clone())
}

/// Draws the admin pages' state into the window (UI thread). Reads the controllers only, and sets the window after.
fn push_admin(ui: &AppWindow) {
    let Some(admin) = services().and_then(|svc| svc.admin) else {
        return;
    };
    let state = ui.global::<AdminPagesState>();

    let tags = admin.tags.view();
    state.set_tags(model(
        tags.tags
            .iter()
            .map(|tag| DriveTagItem {
                id: tag.id.clone().into(),
                name: tag.name.clone().into(),
                color: tag.color.clone().unwrap_or_default().into(),
                sort: tag.sort as i32,
            })
            .collect(),
    ));
    state.set_tags_busy(tags.busy);
    state.set_tags_error(tags.error.clone().into());

    let roles = admin.roles.view();
    state.set_roles(model(
        roles
            .roles
            .iter()
            .map(|role| DriveRoleItem {
                id: role.id.clone().into(),
                name: role.name.clone().into(),
                built_in: role.built_in,
                selected: roles.selected.as_deref() == Some(role.id.as_str()),
            })
            .collect(),
    ));
    state.set_role_options(model(
        roles
            .roles
            .iter()
            .map(|role| SelectOption {
                value: role.id.clone().into(),
                label: role.name.clone().into(),
                ..Default::default()
            })
            .collect(),
    ));
    state.set_permissions(model(
        roles
            .matrix
            .iter()
            .map(|row| DrivePermissionItem {
                key: row.key.clone().into(),
                label: row.label.clone().into(),
                description: row.description.clone().into(),
                granted: row.granted,
                editable: row.editable,
            })
            .collect(),
    ));
    let draft = roles.draft.as_ref();
    state.set_has_draft(draft.is_some());
    state.set_draft_name(draft.map(|d| d.name.clone()).unwrap_or_default().into());
    state.set_draft_is_new(draft.is_some_and(|d| d.id.is_none()));
    state.set_draft_editable(draft.is_some_and(|d| !d.built_in));
    state.set_roles_busy(roles.busy);
    state.set_roles_error(roles.error.clone().into());

    let assign = admin.assign.view();
    state.set_assignments(model(
        assign
            .rows
            .iter()
            .map(|row| DriveAssignmentItem {
                employee_id: row.employee_id.clone().into(),
                name: row.employee_name.clone().unwrap_or_default().into(),
                email: row.email.clone().into(),
                role_id: row.role_id.clone().into(),
            })
            .collect(),
    ));
    state.set_access_busy(assign.busy);
    state.set_access_error(assign.error.clone().into());

    let audit = admin.audit.view();
    state.set_audit_rows(model(audit.rows.iter().map(audit_item).collect()));
    state.set_audit_has_more(audit.has_more);
    state.set_audit_loading(audit.loading);
    state.set_audit_error(audit.error.clone().into());
}

/// One audit row for the list (UI thread).
fn audit_item(row: &AuditRow) -> AuditRowItem {
    AuditRowItem {
        id: row.id.clone().into(),
        at: row.at.clone().into(),
        actor: row.actor.clone().into(),
        area: row.area.clone().into(),
        action: row.action.clone().into(),
        target: row.target.clone().into(),
        scope: row.scope.clone().into(),
        detail: row.detail.clone().into(),
    }
}

/// Opens the asset access page: loads the role options (the roles list), the people to add and the drives to pick from.
/// The people and drives are read here, not through a controller, so their replies are drawn by these callbacks.
fn access_opened() {
    admin_act(|admin| {
        admin.roles.load();
        let Some(weak) = window_weak() else {
            return;
        };
        let people_weak = weak.clone();
        admin.transport.request(
            "GET",
            ADMIN_PEOPLE,
            None,
            Box::new(move |result: Result<Value, DriveError>| {
                let listed = result
                    .map_err(|error| error.message)
                    .and_then(|value| {
                        serde_json::from_value::<Vec<OrgTreeEntry>>(value)
                            .map_err(|_| "Unexpected reply from the server.".to_owned())
                    })
                    .map(|entries| {
                        let mut pairs: Vec<(String, String)> =
                            entries.into_iter().map(|e| (e.id, e.name)).collect();
                        pairs.sort_by(|a, b| a.1.cmp(&b.1));
                        pairs
                    });
                let _ = slint::invoke_from_event_loop(move || {
                    access_people_loaded(people_weak, listed);
                });
            }),
        );
        let drives_weak = weak;
        admin.transport.request(
            "GET",
            ADMIN_DRIVES,
            None,
            Box::new(move |result: Result<Value, DriveError>| {
                let listed = result
                    .map(|value| drive_pairs(&value))
                    .map_err(|error| error.message);
                let _ = slint::invoke_from_event_loop(move || {
                    access_drives_loaded(drives_weak, listed);
                });
            }),
        );
    });
}

/// The people for the add row (UI thread). A failure is shown on the page, and kept apart from the controller's errors.
fn access_people_loaded(weak: Weak<AppWindow>, people: Result<Vec<(String, String)>, String>) {
    let Some(ui) = weak.upgrade() else {
        return;
    };
    let state = ui.global::<AdminPagesState>();
    match people {
        Ok(list) => {
            state.set_access_load_error("".into());
            state.set_people_options(model(
                list.into_iter()
                    .map(|(value, label)| SelectOption {
                        value: value.into(),
                        label: label.into(),
                        ..Default::default()
                    })
                    .collect(),
            ));
        }
        Err(message) => state.set_access_load_error(message.into()),
    }
}

/// The drives to pick from (UI thread).
fn access_drives_loaded(weak: Weak<AppWindow>, drives: Result<Vec<(String, String)>, String>) {
    let Some(ui) = weak.upgrade() else {
        return;
    };
    let state = ui.global::<AdminPagesState>();
    match drives {
        Ok(list) => {
            state.set_access_load_error("".into());
            state.set_drive_options(model(
                list.into_iter()
                    .map(|(value, label)| SelectOption {
                        value: value.into(),
                        label: label.into(),
                        ..Default::default()
                    })
                    .collect(),
            ));
        }
        Err(message) => state.set_access_load_error(message.into()),
    }
}

/// The `(id, title)` pairs of a `GET /v1/drive/drives` reply. A drive with no title shows its id.
fn drive_pairs(value: &Value) -> Vec<(String, String)> {
    value
        .get("drives")
        .and_then(Value::as_array)
        .map(|drives| {
            drives
                .iter()
                .filter_map(|drive| {
                    let id = drive.get("id")?.as_str()?.to_owned();
                    let title = drive
                        .get("title")
                        .and_then(Value::as_str)
                        .filter(|t| !t.trim().is_empty())
                        .map_or_else(|| id.clone(), str::to_owned);
                    Some((id, title))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Adds the chosen person to the picked drive with the chosen role (UI thread). Does nothing until both are chosen.
fn assignment_add_clicked() {
    let Some(ui) = window() else {
        return;
    };
    let state = ui.global::<AdminPagesState>();
    let employee = state.get_add_employee().to_string();
    let role = state.get_add_role().to_string();
    if employee.is_empty() || role.is_empty() {
        return;
    }
    state.set_add_employee("".into());
    admin_act(move |admin| admin.assign.set_role(&employee, &role));
}

/// Applies the audit filter fields and loads the first page (UI thread).
fn audit_apply() {
    let Some(ui) = window() else {
        return;
    };
    let state = ui.global::<AdminPagesState>();
    let filter = AuditFilter {
        area: state.get_audit_area().to_string(),
        action: state.get_audit_action().to_string(),
        actor: state.get_audit_actor().to_string(),
        before: state.get_audit_before().to_string(),
    };
    state.set_audit_expanded_id("".into());
    admin_act(move |admin| admin.audit.set_filter(filter));
}

/// Clears the audit filter fields and loads the unfiltered first page (UI thread).
fn audit_clear() {
    let Some(ui) = window() else {
        return;
    };
    let state = ui.global::<AdminPagesState>();
    state.set_audit_area("".into());
    state.set_audit_action("".into());
    state.set_audit_actor("".into());
    state.set_audit_before("".into());
    state.set_audit_expanded_id("".into());
    admin_act(|admin| admin.audit.set_filter(AuditFilter::default()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_name_their_scope() {
        assert_eq!(scope_of("/home/assets"), Some(Scope::Personal));
        assert_eq!(scope_of("/company/assets"), Some(Scope::Org));
        assert_eq!(
            scope_of("/p/RIM/assets"),
            Some(Scope::Project("RIM".to_owned()))
        );
        assert_eq!(scope_of("/p/RIM/files"), None);
        assert_eq!(scope_of("/home/canvases"), None);
    }

    #[test]
    fn a_drive_must_be_in_the_list() {
        let listed = vec!["user:me".to_owned(), "org:org".to_owned()];
        assert_eq!(
            drive_id_for(&Scope::Personal, &listed, None),
            Some("user:me".to_owned())
        );
        assert_eq!(
            drive_id_for(&Scope::Org, &listed, None),
            Some("org:org".to_owned())
        );
        assert_eq!(
            drive_id_for(
                &Scope::Project("RIM".to_owned()),
                &listed,
                Some("p1".to_owned())
            ),
            None
        );
    }

    #[test]
    fn transfers_follow_the_drive_kinds() {
        assert!(transfer_allowed(
            "org:org",
            "project:p1",
            TransferMode::Move
        ));
        assert!(transfer_allowed("org:org", "user:me", TransferMode::Copy));
        assert!(transfer_allowed(
            "project:p1",
            "user:me",
            TransferMode::Copy
        ));
        assert!(!transfer_allowed(
            "project:p1",
            "user:me",
            TransferMode::Move
        ));
        assert!(!transfer_allowed(
            "project:p1",
            "org:org",
            TransferMode::Copy
        ));
        assert!(!transfer_allowed("user:me", "org:org", TransferMode::Copy));
    }

    #[test]
    fn sizes_and_dates_read_as_text() {
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1536), "1.5 KB");
        assert_eq!(date_text(0.0), "");
        assert_eq!(date_text(365.0 * 86_400_000.0), "1971-01-01");
    }
}
