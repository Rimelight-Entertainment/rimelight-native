//! Glue between the Assets page (`rimelight_personal_feature_storage`, which composes the shared `drive_ui` parts) and the
//! window's `AssetsState` global.
//!
//! The controller answers on worker threads and calls `notify` after each change. The notify posts a re-render to the
//! event loop, where the drive's view and the upload queue map onto the page's Slint structs and thumbnails become
//! `slint::Image`s. The page's actions go back to the drive controller. Uploads pick files with
//! `rimelight_platform::pick_files`. Copying a public link goes through the window's clipboard function.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use drive_ui::upload::{UploadItem, UploadQueue, UploadState};
use drive_ui::{
    DownloadItem, DriveController, DriveView, ItemRef, Pending, SearchHit, SortKey, TransferMode,
    TypeFilter, ViewMode,
};
use rimelight_personal_core::ApiClient;
use rimelight_personal_feature_storage::{AssetsController, Thumb};
use slint::{
    ComponentHandle as _, Image, Model as _, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    Timer, TimerMode, VecModel,
};

use crate::AppWindow;
use crate::generated::{
    AssetsState, DriveCrumb, DriveFileItem, DriveFolderItem, DrivePendingKind, DriveRefItem,
    DriveTagOption, DriveTargetOption, DriveUploadItem, Icons, TableDataRow, TransfersState,
    TreeItem,
};

rimelight_ui_kit::wire_clipboard!(crate::AppWindow);

thread_local! {
    /// The expanded folder ids last given to the Tree (the drive root's id included). The Tree reports the whole list on each
    /// chevron press; the difference from this list is the folder that changed.
    static TREE_EXPANDED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The type pills, in the order the toolbar shows them (the drive toolbar's type index).
const TYPE_ORDER: [TypeFilter; 7] = [
    TypeFilter::All,
    TypeFilter::Images,
    TypeFilter::Videos,
    TypeFilter::Audio,
    TypeFilter::Documents,
    TypeFilter::Archives,
    TypeFilter::Other,
];

/// The sort keys, in the order the toolbar shows them (the drive toolbar's sort index).
const SORT_ORDER: [SortKey; 3] = [SortKey::Name, SortKey::Size, SortKey::Date];

/// What the page last showed of the inspector and the dialog. A re-render must not reset what the person is typing, so
/// the drafts are only set when the item or the dialog changes.
#[derive(Default)]
struct Shown {
    inspected: Option<String>,
    dialog: Option<String>,
}

/// How long the search waits after the last keystroke before it asks the server.
const SEARCH_DELAY: Duration = Duration::from_millis(250);

thread_local! {
    // Read and written on the event loop only (the renders run there).
    static SHOWN: RefCell<Shown> = RefCell::new(Shown::default());
    // The pending search. Replacing it drops the timer before, which cancels that search.
    static SEARCH: RefCell<Option<Timer>> = const { RefCell::new(None) };
}

pub struct Assets {
    controller: Arc<AssetsController>,
    window: slint::Weak<AppWindow>,
}

impl Assets {
    /// Connects `ui` to the Assets controller. `api` is built on `api_base` (`https://host/api`) and `origin` is the
    /// instance origin (`https://host`). `state_dir` holds the uploads in flight. Nothing is fetched until
    /// [`Assets::activate`].
    pub fn new(
        ui: &AppWindow,
        api: ApiClient,
        api_base: &str,
        origin: &str,
        state_dir: PathBuf,
    ) -> Self {
        // The notify closure is built before the controller exists, so it reads the controller from this slot. The slot is
        // filled right after construction, before any change can be reported to the event loop.
        let slot: Arc<OnceLock<Arc<AssetsController>>> = Arc::new(OnceLock::new());
        let weak = ui.as_weak();
        let notify_slot = slot.clone();
        let controller = AssetsController::new(api, api_base, origin, state_dir, move || {
            let slot = notify_slot.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if let Some(assets) = slot.get() {
                    show(&ui, assets);
                }
            });
        });
        let controller = Arc::new(controller);
        let _ = slot.set(controller.clone());
        wire(ui, &controller);
        Self {
            controller,
            window: ui.as_weak(),
        }
    }

    /// The shell calls this when the Assets route is shown.
    pub fn activate(&self) {
        self.controller.activate();
    }

    /// The app-wide drive search (the command palette's drive rows). See [`AssetsController::search_drives`].
    pub fn search_drives(
        &self,
        query: &str,
        cap: usize,
        done: impl FnOnce(Vec<SearchHit>) + Send + 'static,
    ) {
        self.controller.search_drives(query, cap, done);
    }

    /// Reveals an item on the Assets page. See [`AssetsController::reveal`].
    pub fn reveal(&self, drive_id: &str, folder: Option<String>, item: ItemRef) -> bool {
        self.controller.reveal(drive_id, folder, item)
    }

    /// Queues `paths` into the root of the owner's drive. See [`AssetsController::upload_to_root`].
    pub fn upload_to_root(&self, paths: &[PathBuf]) -> bool {
        self.controller.upload_to_root(paths)
    }

    /// Files are dragged over the window: the drop overlay shows, or hides.
    pub fn drop_hover(&self, active: bool) {
        if let Some(ui) = self.window.upgrade() {
            ui.global::<AssetsState>().set_drop_hover(active);
        }
    }

    /// A file was dropped on the window. Winit sends one event per file, so the paths are gathered for a moment and
    /// uploaded as one batch (folders included, their trees recreated).
    pub fn files_dropped(&self, path: PathBuf) {
        thread_local! {
            static PENDING_DROP: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
        }
        if let Some(ui) = self.window.upgrade() {
            ui.global::<AssetsState>().set_drop_hover(false);
        }
        let first = PENDING_DROP.with(|pending| {
            let mut pending = pending.borrow_mut();
            pending.push(path);
            pending.len() == 1
        });
        if first {
            let controller = self.controller.clone();
            Timer::single_shot(Duration::from_millis(100), move || {
                let paths = PENDING_DROP.with(|pending| std::mem::take(&mut *pending.borrow_mut()));
                controller.upload_paths(&paths);
            });
        }
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn text(value: &str) -> SharedString {
    SharedString::from(value)
}

/// A decoded thumbnail as a Slint image.
fn to_image(thumb: &Thumb) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(thumb.width, thumb.height);
    let bytes = buffer.make_mut_bytes();
    if bytes.len() == thumb.rgba.len() {
        bytes.copy_from_slice(&thumb.rgba);
    }
    Image::from_rgba8(buffer)
}

fn icon(icons: &Icons<'_>, name: &str) -> Image {
    icons.invoke_icon_for(name.into())
}

/// The Lucide icon of a file's kind, drawn when it has no thumbnail. Only names the shared icon set ships.
fn kind_icon(mime: &str) -> &'static str {
    match TypeFilter::of_mime(mime) {
        TypeFilter::Images => "image",
        TypeFilter::Videos => "film",
        TypeFilter::Audio => "music",
        TypeFilter::Archives => "archive",
        TypeFilter::Documents | TypeFilter::Other | TypeFilter::All => "file-text",
    }
}

fn type_index(filter: TypeFilter) -> i32 {
    TYPE_ORDER.iter().position(|t| *t == filter).unwrap_or(0) as i32
}

fn type_from_index(index: i32) -> TypeFilter {
    usize::try_from(index)
        .ok()
        .and_then(|i| TYPE_ORDER.get(i))
        .copied()
        .unwrap_or_default()
}

/// Bytes as a short size, such as "3.2 MB".
fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Epoch milliseconds as local "2026-12-04 09:30".
fn format_date(ms: f64) -> String {
    if !ms.is_finite() {
        return String::new();
    }
    chrono::DateTime::from_timestamp_millis(ms as i64)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// Draws the transfers dock (TransfersState): every upload in the queue, then the downloads in flight. Finished uploads
/// and downloads have already left their queues. The header's counts and progress cover the active uploads.
fn push_transfers(ui: &AppWindow, assets: &AssetsController) {
    let transfers = ui.global::<TransfersState>();
    let queue = assets.uploads();
    let downloads = assets.downloads();
    let active: Vec<&UploadItem> = queue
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
    let rows: Vec<DriveUploadItem> = queue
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
        (item.bytes_sent as f64 / item.size as f64) as f32
    };
    DriveUploadItem {
        id: text(&item.id.to_string()),
        name: text(&item.name),
        progress,
        state_text: text(&state_text),
        paused: item.state == UploadState::Paused,
        active: item.state.is_active(),
        failed: matches!(item.state, UploadState::Failed(_)),
        suggested_name: text(&suggested),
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
        id: text(&format!("download-{}", item.id)),
        name: text(&item.name),
        progress,
        state_text: text("Downloading"),
        paused: false,
        active: false,
        failed: false,
        suggested_name: text(""),
        downloading: true,
    }
}

/// The name of a listed item, or empty when it is not in the listing.
fn name_of(view: &DriveView, item: &ItemRef) -> String {
    match item {
        ItemRef::Folder(id) => view
            .folders
            .iter()
            .find(|row| &row.folder.id == id)
            .map(|row| row.folder.name.clone())
            .unwrap_or_default(),
        ItemRef::File(id) => view
            .files
            .iter()
            .find(|row| &row.file.id == id)
            .map(|row| row.file.name.clone())
            .unwrap_or_default(),
    }
}

/// The dialog's identity: changes when a different dialog opens, so its draft is set once per dialog.
fn dialog_key(pending: Option<&Pending>) -> Option<String> {
    Some(match pending? {
        Pending::NewFolder { .. } => "new-folder".to_owned(),
        Pending::Rename { item } => format!("rename:{}", item.id()),
        Pending::RenameConflict { attempted, .. } => format!("name-conflict:{attempted}"),
        Pending::ConfirmTrashReferenced { .. } => "trash-referenced".to_owned(),
        Pending::ConfirmPurge { .. } => "purge".to_owned(),
        Pending::MoveTo { .. } => "move".to_owned(),
        Pending::Transfer { .. } => "transfer".to_owned(),
    })
}

/// The inspector panel's data for one item.
struct Inspected {
    id: String,
    kind: &'static str,
    name: String,
    icon: Image,
    thumbnail: Image,
    has_thumb: bool,
    size: String,
    date: String,
    location: String,
    is_public: bool,
    public_url: String,
    tags: String,
    refs: Vec<DriveRefItem>,
}

fn inspected(
    view: &DriveView,
    assets: &AssetsController,
    icons: &Icons<'_>,
    item: &ItemRef,
) -> Option<Inspected> {
    let location = view
        .path
        .iter()
        .map(|crumb| crumb.name.as_str())
        .collect::<Vec<_>>()
        .join(" / ");
    match item {
        ItemRef::Folder(id) => {
            let row = view.folders.iter().find(|row| &row.folder.id == id)?;
            Some(Inspected {
                id: id.clone(),
                kind: "folder",
                name: row.folder.name.clone(),
                icon: icon(icons, "folder"),
                thumbnail: Image::default(),
                has_thumb: false,
                size: String::new(),
                date: format_date(row.folder.created_at),
                location,
                is_public: false,
                public_url: String::new(),
                tags: String::new(),
                refs: Vec::new(),
            })
        }
        ItemRef::File(id) => {
            let row = view.files.iter().find(|row| &row.file.id == id)?;
            let file = &row.file;
            let thumb = assets.thumb(id);
            // `public_url` reports an error for a private file, so it is only asked for a public one.
            let public_url = if file.public {
                assets
                    .controller()
                    .and_then(|controller| controller.public_url(id))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let refs = if view.refs_for.as_deref() == Some(id.as_str()) {
                view.refs
                    .iter()
                    .map(|reference| DriveRefItem {
                        source_id: text(&reference.source_id),
                        source_kind: text(&reference.source_kind),
                        source_title: text(&reference.source_title),
                        created_text: text(&format_date(reference.created_at)),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            Some(Inspected {
                id: id.clone(),
                kind: "file",
                name: file.name.clone(),
                icon: icon(icons, kind_icon(&file.mime)),
                thumbnail: thumb.as_deref().map(to_image).unwrap_or_default(),
                has_thumb: thumb.is_some(),
                size: format_bytes(file.size),
                date: format_date(file.created_at),
                location,
                is_public: file.public,
                public_url,
                tags: file.tags.join(", "),
                refs,
            })
        }
    }
}

/// The folder tree's items, in pre-order: one per folder, the drive root first with the empty id. The shared Tree shows only
/// the children of an expanded item, and `flatten_folder_tree` lists children only while their parent is expanded.
fn tree_items(view: &DriveView) -> Vec<TreeItem> {
    drive_ui::flatten_folder_tree(&view.tree)
        .iter()
        .map(|row| TreeItem {
            id: text(row.folder.as_deref().unwrap_or("")),
            label: text(&row.name),
            icon: "folder".into(),
            kind: "node".into(),
            has_children: row.has_children,
            depth: row.depth as i32,
            ..Default::default()
        })
        .collect()
}

/// The ids of the expanded folders (the drive root's id, the empty string, included when it is open).
fn tree_expanded(view: &DriveView) -> Vec<String> {
    drive_ui::flatten_folder_tree(&view.tree)
        .iter()
        .filter(|row| row.expanded)
        .map(|row| row.folder.clone().unwrap_or_default())
        .collect()
}

/// The id of the open folder's row, or "" (the drive root) when no folder row is open.
fn tree_selected_folder(view: &DriveView) -> SharedString {
    drive_ui::flatten_folder_tree(&view.tree)
        .iter()
        .find(|row| row.selected)
        .map(|row| text(row.folder.as_deref().unwrap_or("")))
        .unwrap_or_default()
}

/// Maps the drive view, the upload queue and the thumbnails onto the page. Runs on the event loop.
/// The list view's rows: a row per folder, then a row per file, in the order the grid's cards use. The cells are name,
/// size, modified and type.
fn table_rows(view: &DriveView) -> Vec<TableDataRow> {
    // A row's id is its index in the list (folders first): the table reports the index back. Each row carries its icon's
    // name, and the folder rows accept drops.
    let folders = view.folders.iter().map(|row| {
        let cells: Vec<SharedString> = vec![
            text(&row.folder.name),
            SharedString::new(),
            text(&format_date(row.folder.created_at)),
            text("Folder"),
        ];
        (cells, "folder", true)
    });
    let files = view.files.iter().map(|row| {
        let file = &row.file;
        let cells: Vec<SharedString> = vec![
            text(&file.name),
            text(&format_bytes(file.size)),
            text(&format_date(file.created_at)),
            text(&drive_ui::file_type_label(&file.name)),
        ];
        (cells, kind_icon(&file.mime), false)
    });
    folders
        .chain(files)
        .enumerate()
        .map(|(index, (cells, icon_name, drop_target))| TableDataRow {
            id: index.to_string().into(),
            cells: model(cells),
            icon: icon_name.into(),
            drop_target,
            ..Default::default()
        })
        .collect()
}

/// The ids of the selected list rows, in the order of [`table_rows`].
fn table_selected(view: &DriveView) -> Vec<SharedString> {
    view.folders
        .iter()
        .map(|row| row.selected)
        .chain(view.files.iter().map(|row| row.selected))
        .enumerate()
        .filter(|(_, selected)| *selected)
        .map(|(index, _)| text(&index.to_string()))
        .collect()
}

fn show(ui: &AppWindow, assets: &AssetsController) {
    let state = ui.global::<AssetsState>();
    let icons = ui.global::<Icons>();

    state.set_startup_error(text(&assets.startup_error()));
    // The transfers dock shows on every page, so it is drawn on every change, not only while the Assets page is open.
    push_transfers(ui, assets);

    let Some(view) = assets.view() else {
        state.set_notice(text(""));
        state.set_error(text(""));
        state.set_inspector_kind(text(""));
        return;
    };
    let perms = &view.permissions;

    state.set_crumbs(model(
        view.path
            .iter()
            .map(|crumb| DriveCrumb {
                id: text(crumb.id.as_deref().unwrap_or("")),
                name: text(&crumb.name),
            })
            .collect(),
    ));

    // Toolbar.
    if state.get_query().as_str() != view.query {
        state.set_query(text(&view.query));
    }
    state.set_type_index(type_index(view.type_filter));
    let tags: Vec<DriveTagOption> = if view.available_tags.is_empty() {
        Vec::new()
    } else {
        std::iter::once(DriveTagOption {
            value: text(""),
            label: text("All tags"),
            selected: view.tag_filter.is_none(),
        })
        .chain(view.available_tags.iter().map(|tag| DriveTagOption {
            value: text(tag),
            label: text(tag),
            selected: view.tag_filter.as_deref() == Some(tag.as_str()),
        }))
        .collect()
    };
    state.set_tags(model(tags));
    state.set_sort_index(SORT_ORDER.iter().position(|k| *k == view.sort).unwrap_or(0) as i32);
    state.set_sort_desc(view.sort_desc);
    state.set_grid_view(view.view_mode == ViewMode::Grid);
    state.set_trash_view(view.trash);
    state.set_can_view(perms.can_view());
    state.set_can_upload(perms.can_upload());
    state.set_can_new_folder(perms.can_folder_create());

    // Listing.
    state.set_loading(view.loading);
    state.set_table_rows(model(table_rows(&view)));
    state.set_table_selected(model(table_selected(&view)));
    state.set_tree_items(model(tree_items(&view)));
    let expanded = tree_expanded(&view);
    state.set_tree_expanded(model(expanded.iter().map(|id| text(id)).collect()));
    TREE_EXPANDED.with(|cell| *cell.borrow_mut() = expanded);
    state.set_tree_selected_folder(tree_selected_folder(&view));
    state.set_folders(model(
        view.folders
            .iter()
            .map(|row| DriveFolderItem {
                id: text(&row.folder.id),
                name: text(&row.folder.name),
                date_text: text(&format_date(row.folder.created_at)),
                selected: row.selected,
            })
            .collect(),
    ));
    state.set_files(model(
        view.files
            .iter()
            .map(|row| {
                let file = &row.file;
                let thumb = assets.thumb(&file.id);
                DriveFileItem {
                    id: text(&file.id),
                    name: text(&file.name),
                    size_text: text(&format_bytes(file.size)),
                    date_text: text(&format_date(file.created_at)),
                    icon: icon(&icons, kind_icon(&file.mime)),
                    thumbnail: thumb.as_deref().map(to_image).unwrap_or_default(),
                    has_thumb: thumb.is_some(),
                    selected: row.selected,
                    is_public: file.public,
                    tags_text: text(&file.tags.join(", ")),
                    pending: file.upload_state != "ready",
                }
            })
            .collect(),
    ));
    state.set_can_move(perms.can_move());
    state.set_can_download(perms.can_download());
    state.set_can_rename(perms.can_rename());
    state.set_can_copy_out(perms.can_copy_out());
    state.set_can_tag(perms.can_tag());
    state.set_can_trash(perms.can_trash());
    state.set_can_restore(perms.can_restore());
    state.set_can_purge(perms.can_purge());
    state.set_can_public_link(perms.can_public_link());

    state.set_usage(view.usage as f32);
    state.set_limit(view.limit as f32);
    state.set_usage_text(text(&format_bytes(view.usage)));
    state.set_limit_text(text(&format_bytes(view.limit)));

    state.set_error(text(&view.error));
    state.set_notice(text(&view.notice));

    // Inspector. A different item resets the tag draft and asks for its references.
    let inspected_item = view
        .inspector
        .as_ref()
        .and_then(|item| inspected(&view, assets, &icons, item));
    let inspected_id = inspected_item.as_ref().map(|row| row.id.clone());
    let inspect_changed = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        let changed = shown.inspected != inspected_id;
        shown.inspected = inspected_id.clone();
        changed
    });
    match inspected_item {
        Some(row) => {
            state.set_inspector_kind(text(row.kind));
            state.set_inspector_name(text(&row.name));
            state.set_inspector_icon(row.icon.clone());
            state.set_inspector_thumbnail(row.thumbnail.clone());
            state.set_inspector_has_thumb(row.has_thumb);
            state.set_inspector_size_text(text(&row.size));
            state.set_inspector_date_text(text(&row.date));
            state.set_inspector_location_text(text(&row.location));
            state.set_inspector_is_public(row.is_public);
            state.set_inspector_public_url(text(&row.public_url));
            state.set_inspector_tags_text(text(&row.tags));
            state.set_inspector_refs(model(row.refs.clone()));
            if inspect_changed {
                state.set_inspector_tag_draft(text(&row.tags));
                if row.kind == "file"
                    && let Some(controller) = assets.controller()
                {
                    controller.refs(&row.id);
                }
            }
        }
        None => state.set_inspector_kind(text("")),
    }

    // Dialogs.
    let dialog_key = dialog_key(view.pending.as_ref());
    let dialog_changed = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        if shown.dialog == dialog_key {
            false
        } else {
            shown.dialog = dialog_key.clone();
            true
        }
    });
    let mut attempted = String::new();
    let mut suggestion = String::new();
    let mut dialog_refs = Vec::new();
    let mut picker_crumbs = Vec::new();
    let mut picker_folders = Vec::new();
    let mut picker_folder = String::new();
    let mut picker_loading = false;
    let mut targets = Vec::new();
    let mut targets_loading = false;
    let kind = match &view.pending {
        None => DrivePendingKind::None,
        Some(Pending::NewFolder { .. }) => DrivePendingKind::NewFolder,
        Some(Pending::Rename { .. }) => DrivePendingKind::Rename,
        Some(Pending::RenameConflict {
            attempted: name,
            suggestion: proposed,
            ..
        }) => {
            attempted = name.clone();
            suggestion = proposed.clone().unwrap_or_default();
            DrivePendingKind::NameConflict
        }
        Some(Pending::ConfirmTrashReferenced { refs, .. }) => {
            dialog_refs = refs
                .iter()
                .map(|reference| DriveRefItem {
                    source_id: text(&reference.source_id),
                    source_kind: text(&reference.source_kind),
                    source_title: text(&reference.source_title),
                    created_text: text(&format_date(reference.created_at)),
                })
                .collect();
            DrivePendingKind::ConfirmTrashReferenced
        }
        Some(Pending::ConfirmPurge { .. }) => DrivePendingKind::ConfirmPurge,
        Some(Pending::MoveTo { picker, .. }) => {
            picker_crumbs = picker
                .path
                .iter()
                .map(|crumb| DriveCrumb {
                    id: text(crumb.id.as_deref().unwrap_or("")),
                    name: text(&crumb.name),
                })
                .collect();
            picker_folders = picker
                .folders
                .iter()
                .map(|folder| DriveFolderItem {
                    id: text(&folder.id),
                    name: text(&folder.name),
                    date_text: text(&format_date(folder.created_at)),
                    selected: false,
                })
                .collect();
            picker_folder = picker.folder.clone().unwrap_or_default();
            picker_loading = picker.loading;
            DrivePendingKind::MoveTo
        }
        Some(Pending::Transfer {
            targets: found,
            loading,
            ..
        }) => {
            targets = found
                .iter()
                .map(|target| DriveTargetOption {
                    id: text(&target.id),
                    title: text(&target.title),
                })
                .collect();
            targets_loading = *loading;
            DrivePendingKind::Transfer
        }
    };
    if dialog_changed {
        // Rename starts from the current name; a name conflict starts from the name that clashed.
        let draft = match &view.pending {
            Some(Pending::Rename { item }) => name_of(&view, item),
            Some(Pending::RenameConflict { attempted, .. }) => attempted.clone(),
            _ => String::new(),
        };
        state.set_dialog_name_draft(text(&draft));
    }
    state.set_dialog_pending(kind);
    state.set_dialog_item_count(view.selection.len() as i32);
    state.set_dialog_attempted_name(text(&attempted));
    state.set_dialog_suggestion(text(&suggestion));
    state.set_dialog_refs(model(dialog_refs));
    state.set_dialog_picker_crumbs(model(picker_crumbs));
    state.set_dialog_picker_folders(model(picker_folders));
    state.set_dialog_picker_folder(text(&picker_folder));
    state.set_dialog_picker_loading(picker_loading);
    state.set_dialog_targets(model(targets));
    state.set_dialog_targets_loading(targets_loading);
}

/// The item a page action names, by the grid's kind ("folder" or "file") and id.
fn item_of(kind: &str, id: &str) -> Option<ItemRef> {
    match kind {
        "folder" => Some(ItemRef::Folder(id.to_owned())),
        "file" => Some(ItemRef::File(id.to_owned())),
        _ => None,
    }
}

/// Milliseconds since the first call, for the controller's double-click check.
fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// Runs `act` on the drive controller, when the owner's drive is found.
fn drive(assets: &AssetsController, act: impl FnOnce(&DriveController)) {
    if let Some(controller) = assets.controller() {
        act(&controller);
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// Where files opened from the drive are kept: `<temp>/rimelight-personal/drive-open`.
fn open_cache_root() -> PathBuf {
    std::env::temp_dir().join("rimelight-personal")
}

/// The browser cannot write the cache file or start a program, so the page says so.
#[cfg(target_arch = "wasm32")]
fn open_file(controller: &DriveController, _id: &str) {
    controller.report("Opening files is not available in the browser.");
}

/// Opens file `id` with the system's default program, after downloading it to the cache. The opener runs on whichever
/// thread finishes the download; a failure already shows on the page.
#[cfg(not(target_arch = "wasm32"))]
fn open_file(controller: &DriveController, id: &str) {
    controller.open(id, open_cache_root(), |result| {
        if let Ok(path) = result {
            let _ = crate::platform::open_url(&path.to_string_lossy());
        }
    });
}

/// The items a download acts on: the selection when the item is part of it, otherwise the item alone.
fn download_targets(controller: &DriveController, item: ItemRef) -> Vec<ItemRef> {
    let selection = controller.view().selection;
    if selection.contains(&item) {
        selection
    } else {
        vec![item]
    }
}

/// Downloads `items` to a place the person picks: one file gets a save dialog, anything else (several items, or a folder)
/// gets a folder picker and lands in that folder.
fn download_items(controller: &DriveController, items: Vec<ItemRef>) {
    // The Download entries are disabled without `drive.download`, so there is nothing to ask for.
    let view = controller.view();
    if !view.permissions.can_download() {
        return;
    }
    let single_file = match items.as_slice() {
        [ItemRef::File(id)] => Some(id.clone()),
        _ => None,
    };
    match single_file {
        Some(id) => {
            let name = items
                .first()
                .map(|item| name_of(&view, item))
                .unwrap_or_default();
            let Some(path) = rimelight_platform::save_file_dialog(&name, &[]) else {
                return;
            };
            controller.download(&id, path, |_| {});
        }
        None => {
            let Some(dir) = rimelight_platform::pick_folder() else {
                return;
            };
            controller.download_items(items, dir);
        }
    }
}

/// The search text changed. The search waits for a pause in typing, so each keystroke does not reach the server.
fn search_changed(assets: &Arc<AssetsController>, query: String) {
    let assets = assets.clone();
    let timer = Timer::default();
    timer.start(TimerMode::SingleShot, SEARCH_DELAY, move || {
        drive(&assets, |c| c.search(&query));
    });
    SEARCH.with(|cell| *cell.borrow_mut() = Some(timer));
}

/// A context-menu action on `item`. Actions that work on the selection select the item first, so they act on it alone.
fn item_action(controller: &DriveController, action: &str, item: ItemRef) {
    let id = item.id().to_owned();
    match action {
        "open" => {
            if matches!(item, ItemRef::Folder(_)) {
                controller.open_folder(Some(id));
            } else {
                open_file(controller, &id);
            }
        }
        "download" => download_items(controller, download_targets(controller, item)),
        "rename" => controller.open_rename(item),
        "move" => {
            controller.select(item);
            controller.open_move_to();
        }
        "copy" => {
            controller.select(item);
            controller.open_transfer(TransferMode::Copy);
        }
        // The inspector holds the tags and the public switch.
        "tags" | "public-link" => controller.inspect(Some(item)),
        "trash" => {
            controller.select(item);
            controller.trash(false);
        }
        "restore" => {
            controller.select(item);
            controller.restore();
        }
        "purge" => {
            controller.select(item);
            controller.purge();
        }
        _ => {}
    }
}

/// Runs an action on the item the inspector shows.
fn inspected_action(assets: &AssetsController, action: &'static str) {
    drive(assets, |controller| {
        if let Some(item) = controller.view().inspector {
            item_action(controller, action, item);
        }
    });
}

/// Runs an upload queue action on the upload named by `id`.
fn upload_action(assets: &AssetsController, id: &str, act: impl FnOnce(&UploadQueue, u64)) {
    if let Ok(id) = id.parse::<u64>() {
        act(&assets.upload_queue(), id);
    }
}

fn wire(ui: &AppWindow, assets: &Arc<AssetsController>) {
    let state = ui.global::<AssetsState>();
    let weak = ui.as_weak();

    let a = assets.clone();
    state.on_crumb_activated(move |id| {
        drive(&a, |c| {
            c.open_folder((!id.is_empty()).then(|| id.to_string()));
        })
    });

    let a = assets.clone();
    state.on_query_changed(move |query| search_changed(&a, query.to_string()));

    let a = assets.clone();
    state.on_visible_range_changed(move |first, last| a.ensure_thumb_range(first, last));

    let a = assets.clone();
    state.on_type_picked(move |index| drive(&a, |c| c.set_type_filter(type_from_index(index))));

    let a = assets.clone();
    state.on_tag_picked(move |value| {
        drive(&a, |c| {
            c.set_tag_filter((!value.is_empty()).then(|| value.to_string()));
        })
    });

    // Picking the active key flips the direction; picking another key sorts ascending by it.
    let a = assets.clone();
    state.on_sort_picked(move |index| {
        drive(&a, |c| {
            let key = SORT_ORDER
                .get(index.max(0) as usize)
                .copied()
                .unwrap_or_default();
            let view = c.view();
            let descending = key == view.sort && !view.sort_desc;
            c.set_sort(key, descending);
        })
    });

    let a = assets.clone();
    state.on_grid_view_requested(move |grid| {
        drive(&a, |c| {
            c.set_view_mode(if grid { ViewMode::Grid } else { ViewMode::List });
        })
    });

    let a = assets.clone();
    state.on_new_folder_requested(move || drive(&a, |c| c.open_new_folder()));

    let a = assets.clone();
    state.on_trash_view_requested(move || drive(&a, |c| c.toggle_trash()));

    let a = assets.clone();
    state.on_tree_folder_clicked(move |id| {
        let folder = (!id.is_empty()).then(|| id.to_string());
        drive(&a, |c| c.open_folder(folder));
    });

    let a = assets.clone();
    state.on_tree_folder_expanded(move |ids| {
        // The Tree reports the whole expanded list. The one id that differs from the last list is the chevron pressed.
        let now: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        let before =
            TREE_EXPANDED.with(|cell| std::mem::replace(&mut *cell.borrow_mut(), now.clone()));
        let opened = now
            .iter()
            .filter(|id| !before.contains(id))
            .map(|id| (id, true));
        let closed = before
            .iter()
            .filter(|id| !now.contains(id))
            .map(|id| (id, false));
        for (id, expanded) in opened.chain(closed) {
            let folder = (!id.is_empty()).then(|| id.clone());
            drive(&a, |c| c.tree_toggle(folder, expanded));
        }
    });

    let a = assets.clone();
    state.on_upload_requested(move || {
        // The file dialog blocks until the person answers, as the other pages' pickers do.
        let paths = rimelight_platform::pick_files(&[], true);
        if !paths.is_empty() {
            a.upload_paths(&paths);
        }
    });

    // The folder picked is uploaded into the open folder, as a folder of its own name.
    let a = assets.clone();
    state.on_upload_folder_requested(move || {
        let Some(dir) = rimelight_platform::pick_folder() else {
            return;
        };
        drive(&a, |c| c.upload_paths(vec![dir]));
    });

    // Double clicks are detected here, not by the toolkit: each click rebuilds the cells, which drops its state.
    let a = assets.clone();
    state.on_item_clicked(move |kind, id, ctrl, shift| {
        let Some(item) = item_of(&kind, &id) else {
            return;
        };
        let double = !ctrl
            && !shift
            && a.controller()
                .is_some_and(|c| c.register_click(&item, now_ms()));
        if double {
            drive(&a, |c| match item {
                ItemRef::Folder(folder) => c.open_folder(Some(folder)),
                file @ ItemRef::File(_) => c.inspect(Some(file)),
            });
            return;
        }
        drive(&a, |c| {
            if shift {
                c.range_select(item);
            } else if ctrl {
                c.toggle(item);
            } else {
                c.select(item);
            }
        })
    });

    state.on_item_double_clicked(|_, _| {});

    let a = assets.clone();
    state.on_item_action(move |action, kind, id| {
        let Some(item) = item_of(&kind, &id) else {
            return;
        };
        drive(&a, |c| item_action(c, &action, item))
    });

    // Drag onto a folder moves the dragged item into it.
    let a = assets.clone();
    state.on_item_dropped(move |kind, id, target| {
        let Some(item) = item_of(&kind, &id) else {
            return;
        };
        if target.is_empty() {
            return;
        }
        let target = target.to_string();
        // As Space does: the move dialog opens on the dragged item, and the move runs into the target folder.
        drive(&a, |c| {
            c.select(item);
            c.open_move_to();
            c.move_to(Some(target));
        })
    });

    let a = assets.clone();
    state.on_inspector_download_requested(move || inspected_action(&a, "download"));

    let a = assets.clone();
    state.on_inspector_rename_requested(move || inspected_action(&a, "rename"));

    let a = assets.clone();
    state.on_inspector_trash_requested(move || inspected_action(&a, "trash"));

    let a = assets.clone();
    state.on_inspector_save_tags_requested(move |value| {
        drive(&a, |c| {
            if let Some(ItemRef::File(id)) = c.view().inspector {
                let tags: Vec<String> = value
                    .split(',')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(str::to_owned)
                    .collect();
                c.set_tags(&id, tags);
            }
        })
    });

    let a = assets.clone();
    state.on_inspector_public_changed_requested(move |on| {
        drive(&a, |c| {
            if let Some(ItemRef::File(id)) = c.view().inspector {
                c.set_public(&id, on);
            }
        })
    });

    let a = assets.clone();
    state.on_inspector_copy_link_requested(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        drive(&a, |c| {
            if let Some(ItemRef::File(id)) = c.view().inspector
                && let Some(url) = c.public_url(&id)
            {
                copy_text(&ui, &url);
            }
        })
    });

    let a = assets.clone();
    state.on_dialog_dismissed(move || drive(&a, |c| c.close_pending()));

    let a = assets.clone();
    state.on_dialog_submit_requested(move |name| {
        drive(&a, |c| match c.view().pending {
            Some(Pending::NewFolder { .. }) => c.new_folder(&name),
            Some(Pending::Rename { item }) => c.rename(item, &name),
            Some(Pending::RenameConflict { .. }) => c.resolve_conflict(&name),
            _ => {}
        })
    });

    let a = assets.clone();
    state.on_dialog_accept_suggestion_requested(move || drive(&a, |c| c.accept_conflict()));

    let a = assets.clone();
    state.on_dialog_confirm_requested(move || {
        drive(&a, |c| match c.view().pending {
            Some(Pending::ConfirmTrashReferenced { .. }) => c.confirm_referenced(),
            Some(Pending::ConfirmPurge { .. }) => c.confirm_purge(),
            _ => {}
        })
    });

    let a = assets.clone();
    state.on_dialog_picker_open_requested(move |folder| {
        drive(&a, |c| {
            c.move_picker((!folder.is_empty()).then(|| folder.to_string()))
        })
    });

    let a = assets.clone();
    state.on_dialog_move_here_requested(move || {
        drive(&a, |c| {
            if let Some(Pending::MoveTo { picker, .. }) = c.view().pending {
                c.move_to(picker.folder);
            }
        })
    });

    let a = assets.clone();
    state.on_dialog_transfer_requested(move |target, to_move| {
        let mode = if to_move {
            TransferMode::Move
        } else {
            TransferMode::Copy
        };
        drive(&a, |c| c.transfer(&target, mode))
    });

    let transfers = ui.global::<TransfersState>();

    let a = assets.clone();
    transfers.on_pause_requested(move |id| upload_action(&a, &id, |q, n| q.pause(n)));

    let a = assets.clone();
    transfers.on_resume_requested(move |id| upload_action(&a, &id, |q, n| q.resume(n)));

    let a = assets.clone();
    transfers.on_cancel_requested(move |id| upload_action(&a, &id, |q, n| q.cancel(n)));

    let a = assets.clone();
    transfers.on_retry_requested(move |id| upload_action(&a, &id, |q, n| q.retry(n)));

    let a = assets.clone();
    transfers
        .on_accept_name_requested(move |id| upload_action(&a, &id, |q, n| q.accept_suggestion(n)));

    let a = assets.clone();
    state.on_dismiss_error_requested(move || drive(&a, |c| c.clear_error()));
}
