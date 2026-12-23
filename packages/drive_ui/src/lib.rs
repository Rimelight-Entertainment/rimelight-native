//! The drive (asset browser) controller: plain Rust with no Slint.
//!
//! The wire types and paths follow `packages/drive` (the HTTP routes in its README and the JSON shapes in
//! `src/types.ts`, camelCase). Each app mounts that API at its own root (Space `/v1/drive`, Personal `/api/drive`), and
//! the transport prefixes every path it is given.
//!
//! Threading: a [`DriveTransport`] may answer on another thread or synchronously inside `request`. The state lock is
//! never held across a transport call or an `on_change` call, so a synchronous reply can re-enter the controller. Every
//! listing load carries a generation number, and a reply for a folder, search or trash view the user has left is
//! ignored. Each action checks its permission first and sets [`DriveView::error`] instead of calling the server.
//!
//! Every app maps [`DriveView`] onto its own generated Slint types. This crate never names a Slint type.

pub mod admin;

/// The upload queue reads local files and runs threads, so it is native only. The web gets a stub with the same names
/// that fails every upload with a clear message, so the pages compile unchanged.
#[cfg(not(target_arch = "wasm32"))]
pub mod upload;

/// The web stub of [`upload`]: the same names, and every file put in the queue fails at once.
#[cfg(target_arch = "wasm32")]
pub mod upload {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use crate::DriveTransport;

    /// Why an upload fails on the web.
    const UNAVAILABLE: &str = "Uploads are not available in the browser.";

    /// Where an upload is, as the uploads panel shows it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum UploadState {
        Queued,
        Uploading,
        Paused,
        Failed(String),
        NameConflict { suggestion: Option<String> },
        Done,
    }

    impl UploadState {
        /// Queued, uploading or paused: the upload is still going.
        pub fn is_active(&self) -> bool {
            matches!(self, Self::Queued | Self::Uploading | Self::Paused)
        }
    }

    /// One upload in the queue.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct UploadItem {
        pub id: u64,
        pub name: String,
        pub drive_id: String,
        pub bytes_sent: u64,
        pub size: u64,
        pub state: UploadState,
    }

    /// A snapshot of the queue.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct UploadView {
        pub items: Vec<UploadItem>,
        /// Always empty on the web: no upload runs there.
        pub finished: Vec<UploadItem>,
    }

    /// The web's upload queue: it keeps the items it was given, each failed, and runs nothing.
    #[derive(Clone)]
    pub struct UploadQueue {
        items: Arc<Mutex<Vec<UploadItem>>>,
    }

    impl UploadQueue {
        pub fn new(
            _transport: Arc<dyn DriveTransport>,
            _state_dir: impl Into<PathBuf>,
            _on_change: impl Fn(UploadView) + Send + Sync + 'static,
        ) -> Self {
            Self {
                items: Arc::new(Mutex::new(Vec::new())),
            }
        }

        /// A snapshot of the queue.
        pub fn view(&self) -> UploadView {
            UploadView {
                finished: Vec::new(),
                items: self
                    .items
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone(),
            }
        }

        /// Adds `path` as a failed upload, so the panel says why nothing was sent. Returns the item's id.
        pub fn enqueue(
            &self,
            drive_id: impl Into<String>,
            _folder_id: Option<String>,
            path: impl Into<PathBuf>,
        ) -> u64 {
            let path: PathBuf = path.into();
            let name = path
                .file_name()
                .map_or_else(|| "upload".to_owned(), |n| n.to_string_lossy().into_owned());
            let mut items = self
                .items
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let id = items.len() as u64 + 1;
            items.push(UploadItem {
                id,
                name,
                drive_id: drive_id.into(),
                bytes_sent: 0,
                size: 0,
                state: UploadState::Failed(UNAVAILABLE.to_owned()),
            });
            id
        }

        /// Nothing is saved on the web, so there is nothing to resume.
        pub fn resume_pending(&self) {}

        pub fn pause(&self, _id: u64) {}

        pub fn resume(&self, _id: u64) {}

        /// A web upload stays failed: there is nothing to run again.
        pub fn retry(&self, _id: u64) {}

        pub fn cancel(&self, _id: u64) {}

        pub fn accept_suggestion(&self, _id: u64) {}
    }
}

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// The page's Slint markup, for an app's build script to register as the library path `drive_ui`.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

// ---------------------------------------------------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------------------------------------------------

/// The app's authenticated HTTP client. Paths are relative to the drive API root, for example `/drives/<id>/list`.
///
/// Each `reply` is called exactly once. It may be called before the method returns.
pub trait DriveTransport: Send + Sync {
    /// A JSON request. `body` is sent as JSON when it is `Some`. `DELETE` may carry a body, as the purge route does.
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    );

    /// A raw `PUT` of `bytes` to `path` (an upload part or a thumbnail). The reply is the server's JSON. The transport
    /// must send a `Content-Length` header with the exact byte count: the server answers 411 without it, and 400 when
    /// the body length differs from it.
    fn put_bytes(
        &self,
        path: &str,
        bytes: Vec<u8>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    );

    /// The absolute URL of `path` under the drive API root. Thumbnails are fetched through the transport, so this is only
    /// the URL.
    fn content_url(&self, path: &str) -> String;

    /// Streams the bytes of the `GET` at `path` (a drive path such as `/drives/<id>/files/<fid>/content`) into `dest`, with
    /// the session the transport already sends. Files can be gigabytes, so the body is written chunk by chunk and never held
    /// whole. The bytes go to `dest` with `.part` appended, which is renamed to `dest` on success and removed on failure.
    ///
    /// `progress` gets `(received, total)` as the body arrives, with `total` zero when the length is unknown. `reply` is
    /// called once with the outcome. A transport that cannot stream answers with an error.
    fn download(
        &self,
        path: &str,
        dest: PathBuf,
        progress: Box<dyn Fn(u64, u64) + Send>,
        reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
    );
}

/// A failed request.
///
/// `status` is the HTTP status, or `None` when no response arrived or it did not parse. `code` is the server's
/// machine-readable error (the `error` field of its JSON body, such as `"name_taken"`). Transports fill these in,
/// usually with [`DriveError::from_body`], which also reads the other fields the server sends:
/// - `message`: the human text of `quota`, `invalid` and similar replies (empty or absent otherwise).
/// - `suggestion`: on the 409 `name_taken` reply, the free name to retry with.
/// - `refs`: on the 409 `referenced` reply, the items that still reference the file being deleted.
/// - `permission`: on the 403 `forbidden` reply, the permission the caller lacks.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveError {
    pub status: Option<u16>,
    pub code: Option<String>,
    pub message: String,
    /// On `name_taken`: the free name the server suggests, such as `"name (2).ext"`.
    pub suggestion: Option<String>,
    /// On `referenced`: the items that still reference the file being deleted. Boxed, with the other large fields kept
    /// small, so a `Result<_, DriveError>` stays under clippy's `result_large_err` limit.
    pub refs: Box<[DriveRef]>,
    /// On `forbidden`: the permission the caller lacks, such as `"drive.upload"`.
    pub permission: Option<String>,
}

impl DriveError {
    pub fn new(status: Option<u16>, code: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.map(str::to_owned),
            message: message.into(),
            suggestion: None,
            refs: Vec::new().into_boxed_slice(),
            permission: None,
        }
    }

    /// Builds the error from a parsed JSON error body. `fallback` is the message when the body has none.
    pub fn from_body(status: Option<u16>, body: &Value, fallback: &str) -> Self {
        let code = body.get("error").and_then(Value::as_str).map(str::to_owned);
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| fallback.to_owned());
        let suggestion = body
            .get("suggestion")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let refs = body
            .get("refs")
            .cloned()
            .and_then(|list| serde_json::from_value::<Vec<DriveRef>>(list).ok())
            .unwrap_or_default()
            .into_boxed_slice();
        let permission = body
            .get("permission")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Self {
            status,
            code,
            message,
            suggestion,
            refs,
            permission,
        }
    }

    pub fn is_name_taken(&self) -> bool {
        self.code.as_deref() == Some("name_taken")
    }

    pub fn is_referenced(&self) -> bool {
        self.code.as_deref() == Some("referenced")
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------------------------------------------------

/// Progress reaches the page once per this many received bytes, and at the end, so a large file does not repaint per chunk.
const NOTIFY_EVERY: u64 = 1024 * 1024;

/// The part file a download writes: `dest` with `.part` appended. [`PartFile::finish`] renames it to `dest`. Dropped
/// without `finish` (an error, or a stream that ends early), it is closed and removed, so no partial file is left behind.
/// Transports write their downloads through this. Native only: the web has no file system to write to.
#[cfg(not(target_arch = "wasm32"))]
pub struct PartFile {
    writer: Option<BufWriter<File>>,
    part: PathBuf,
    dest: PathBuf,
    renamed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl PartFile {
    /// Creates the parent directories of `dest` and the part file (replacing a leftover one).
    pub fn create(dest: &Path) -> io::Result<Self> {
        if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let mut part_name = dest.as_os_str().to_owned();
        part_name.push(".part");
        let part = PathBuf::from(part_name);
        let file = File::create(&part)?;
        Ok(Self {
            writer: Some(BufWriter::with_capacity(1024 * 1024, file)),
            part,
            dest: dest.to_path_buf(),
            renamed: false,
        })
    }

    /// Appends `bytes` to the part file.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self.writer.as_mut() {
            Some(writer) => writer.write_all(bytes),
            None => Err(io::Error::other("the download is closed")),
        }
    }

    /// Flushes and closes the part file, then renames it to the destination.
    pub fn finish(mut self) -> io::Result<()> {
        if let Some(mut writer) = self.writer.take() {
            writer.flush()?;
        }
        fs::rename(&self.part, &self.dest)?;
        self.renamed = true;
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for PartFile {
    fn drop(&mut self) {
        // The handle closes first: Windows will not remove an open file.
        self.writer.take();
        if !self.renamed {
            let _ = fs::remove_file(&self.part);
        }
    }
}

/// One download in flight, as the transfers panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadItem {
    pub id: u64,
    pub name: String,
    pub received: u64,
    /// The server's length when it sent one, else the listing's size.
    pub total: u64,
}

struct DownloadEntry {
    item: DownloadItem,
    /// The byte count the page was last told about.
    notified: u64,
}

#[derive(Default)]
struct DownloadState {
    entries: Vec<DownloadEntry>,
    next_id: u64,
}

/// The downloads in flight. A download leaves the list when it finishes, succeeds or fails; its outcome goes to the
/// caller's reply. Clone it freely: every clone shares the same list. The app builds one for its whole session, so the
/// transfers panel shows downloads whichever page started them.
#[derive(Clone)]
pub struct DownloadQueue {
    transport: Arc<dyn DriveTransport>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<DownloadState>>,
}

impl DownloadQueue {
    /// `on_change` runs after every change to the list, on whichever thread made it.
    pub fn new(transport: Arc<dyn DriveTransport>, on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            transport,
            on_change,
            state: Arc::new(Mutex::new(DownloadState::default())),
        }
    }

    /// The downloads in flight, in the order they started.
    pub fn items(&self) -> Vec<DownloadItem> {
        self.lock()
            .entries
            .iter()
            .map(|entry| entry.item.clone())
            .collect()
    }

    /// Starts streaming `path` to `dest`. `size` is the listing's size, shown until the server's length is known. `done`
    /// runs once, after the download has left the list. Returns the download's id.
    pub fn start(
        &self,
        name: &str,
        path: &str,
        dest: PathBuf,
        size: u64,
        done: impl FnOnce(Result<(), DriveError>) + Send + 'static,
    ) -> u64 {
        let id = {
            let mut state = self.lock();
            state.next_id += 1;
            let id = state.next_id;
            state.entries.push(DownloadEntry {
                item: DownloadItem {
                    id,
                    name: name.to_owned(),
                    received: 0,
                    total: size,
                },
                notified: 0,
            });
            id
        };
        (self.on_change)();
        let progress_queue = self.clone();
        let progress: Box<dyn Fn(u64, u64) + Send> =
            Box::new(move |received, total| progress_queue.progress(id, received, total));
        let finish_queue = self.clone();
        let reply: Box<dyn FnOnce(Result<(), DriveError>) + Send> = Box::new(move |result| {
            finish_queue.remove(id);
            done(result);
        });
        self.transport.download(path, dest, progress, reply);
        id
    }

    fn progress(&self, id: u64, received: u64, total: u64) {
        let notify = {
            let mut state = self.lock();
            match state.entries.iter_mut().find(|entry| entry.item.id == id) {
                Some(entry) => {
                    entry.item.received = received;
                    if total > 0 {
                        entry.item.total = total;
                    }
                    let finished = total > 0 && received >= total;
                    if finished || received.saturating_sub(entry.notified) >= NOTIFY_EVERY {
                        entry.notified = received;
                        true
                    } else {
                        false
                    }
                }
                None => false,
            }
        };
        if notify {
            (self.on_change)();
        }
    }

    fn remove(&self, id: u64) {
        self.lock().entries.retain(|entry| entry.item.id != id);
        (self.on_change)();
    }

    fn lock(&self) -> MutexGuard<'_, DownloadState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------------------------------

/// Every permission the drive module knows, as `DRIVE_PERMISSIONS` in `packages/drive` names them.
pub const DRIVE_PERMISSIONS: [&str; 14] = [
    "drive.view",
    "drive.download",
    "drive.upload",
    "drive.folder.create",
    "drive.rename",
    "drive.move",
    "drive.copy_out",
    "drive.tag",
    "drive.trash",
    "drive.restore",
    "drive.purge",
    "drive.public_link",
    "drive.permissions.manage",
    "drive.quota.view",
];

/// The caller's effective permissions on one drive, as `GET /drives/:id` returns them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    granted: BTreeSet<String>,
}

impl Permissions {
    pub fn new<I, S>(permissions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            granted: permissions.into_iter().map(Into::into).collect(),
        }
    }

    /// True when `permission` (such as `"drive.upload"`) is granted.
    pub fn can(&self, permission: &str) -> bool {
        self.granted.contains(permission)
    }

    pub fn can_view(&self) -> bool {
        self.can("drive.view")
    }

    pub fn can_download(&self) -> bool {
        self.can("drive.download")
    }

    pub fn can_upload(&self) -> bool {
        self.can("drive.upload")
    }

    pub fn can_folder_create(&self) -> bool {
        self.can("drive.folder.create")
    }

    pub fn can_rename(&self) -> bool {
        self.can("drive.rename")
    }

    pub fn can_move(&self) -> bool {
        self.can("drive.move")
    }

    pub fn can_copy_out(&self) -> bool {
        self.can("drive.copy_out")
    }

    pub fn can_tag(&self) -> bool {
        self.can("drive.tag")
    }

    pub fn can_trash(&self) -> bool {
        self.can("drive.trash")
    }

    pub fn can_restore(&self) -> bool {
        self.can("drive.restore")
    }

    pub fn can_purge(&self) -> bool {
        self.can("drive.purge")
    }

    pub fn can_public_link(&self) -> bool {
        self.can("drive.public_link")
    }

    pub fn can_permissions_manage(&self) -> bool {
        self.can("drive.permissions.manage")
    }

    pub fn can_quota_view(&self) -> bool {
        self.can("drive.quota.view")
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Wire types (camelCase, as `packages/drive/src/types.ts` and the README define them)
// ---------------------------------------------------------------------------------------------------------------------

/// One drive, as `GET /drives` lists it: with the caller's usage, quota and permissions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveSummary {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub usage: u64,
    #[serde(default)]
    pub limit: u64,
    #[serde(default)]
    pub permissions: Vec<String>,
}

/// `DriveFolder` in the server's `DriveFolder` row (`packages/drive/src/types.ts`). Timestamps are epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFolder {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub name: String,
    pub created_at: f64,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub trashed_at: Option<f64>,
    #[serde(default)]
    pub trashed_by: Option<String>,
    /// Live subfolders directly under this folder. Zero means the folder has nothing to expand.
    #[serde(default)]
    pub child_folder_count: u64,
    /// Search hits only: the folder's full path, its own name included, such as `"Projects/Art"`.
    #[serde(default)]
    pub path: Option<String>,
}

/// `DriveFile` in the server's `DriveFile` row. Timestamps are epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    #[serde(default)]
    pub folder_id: Option<String>,
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub has_thumb: bool,
    #[serde(default)]
    pub width: Option<u64>,
    #[serde(default)]
    pub height: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub public: bool,
    pub created_at: f64,
    #[serde(default)]
    pub created_by: String,
    pub updated_at: f64,
    #[serde(default)]
    pub trashed_at: Option<f64>,
    #[serde(default)]
    pub trashed_by: Option<String>,
    /// `"pending"` or `"ready"`.
    #[serde(default)]
    pub upload_state: String,
    /// The tag ids on the file, sorted. Empty for rows from servers that predate tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Search hits only: the file's full path, its own name included, such as `"Projects/Art/cat.png"`.
    #[serde(default)]
    pub path: Option<String>,
}

/// One breadcrumb of the page's path. `id` is `None` for the drive root, which the page always puts first.
///
/// The server's `path` lists only the folders from the top level down to the open folder, and omits the root, so
/// the controller builds these from [`CrumbRow`]s (see `root_path`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathCrumb {
    pub id: Option<String>,
    pub name: String,
}

/// One folder of the server's `path` array: `{id, name}`, always with an id. Never the root.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CrumbRow {
    pub id: String,
    pub name: String,
}

/// The page's breadcrumb path: the root (named `title`, id `None`), then the server's folders.
fn root_path(title: &str, crumbs: Vec<CrumbRow>) -> Vec<PathCrumb> {
    std::iter::once(PathCrumb {
        id: None,
        name: title.to_owned(),
    })
    .chain(crumbs.into_iter().map(|c| PathCrumb {
        id: Some(c.id),
        name: c.name,
    }))
    .collect()
}

/// A reference from another item (a page, doc, issue, canvas...) to a file. `DriveRef` in `types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveRef {
    pub file_id: String,
    pub source_kind: String,
    pub source_id: String,
    pub source_title: String,
    pub created_at: f64,
}

/// `POST /drives/:id/folders`: the folder that was made, as `{folder}`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct FolderReply {
    folder: DriveFolder,
}

/// `GET /drives/:id/list?folder=&trash=0|1`: the folder's live children and the path down to it (root omitted).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ListResponse {
    #[serde(default)]
    pub folders: Vec<DriveFolder>,
    #[serde(default)]
    pub files: Vec<DriveFile>,
    #[serde(default)]
    pub path: Vec<CrumbRow>,
}

/// `GET /drives/:id/search?q=&type=&tag=`: live, ready hits. Folders come back only without `type` and `tag`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SearchResponse {
    #[serde(default)]
    pub folders: Vec<DriveFolder>,
    #[serde(default)]
    pub files: Vec<DriveFile>,
}

// ---------------------------------------------------------------------------------------------------------------------
// Small types the page uses
// ---------------------------------------------------------------------------------------------------------------------

/// A folder or a file, by id. The selection, the inspector and every bulk action use it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ItemRef {
    Folder(String),
    File(String),
}

impl ItemRef {
    pub fn id(&self) -> &str {
        match self {
            ItemRef::Folder(id) | ItemRef::File(id) => id.as_str(),
        }
    }
}

/// The type filter, by mime group (the server's `mimeGroup`). `All` applies no filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeFilter {
    #[default]
    All,
    Images,
    Videos,
    Audio,
    Documents,
    Archives,
    Other,
}

/// The server's archive mime types (`ARCHIVE_MIMES` in `packages/drive/src/media.ts`).
const ARCHIVE_MIMES: [&str; 10] = [
    "application/zip",
    "application/x-zip-compressed",
    "application/x-tar",
    "application/gzip",
    "application/x-gzip",
    "application/x-7z-compressed",
    "application/vnd.rar",
    "application/x-rar-compressed",
    "application/x-bzip2",
    "application/x-xz",
];

/// The server's document mime types (`DOCUMENT_MIMES` in `packages/drive/src/media.ts`).
const DOCUMENT_MIMES: [&str; 11] = [
    "application/pdf",
    "application/rtf",
    "application/msword",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/json",
    "application/xml",
    "application/epub+zip",
    "application/vnd.oasis.opendocument.text",
    "application/vnd.oasis.opendocument.spreadsheet",
    "application/vnd.oasis.opendocument.presentation",
];

/// The Type column's text for a file: its extension in capitals (`PDF`), or `File` when the name has none.
pub fn file_type_label(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => ext.to_ascii_uppercase(),
        _ => "File".to_owned(),
    }
}

impl TypeFilter {
    /// The mime group of `mime`, as the server's `mimeGroup` maps it: parameters and case are ignored.
    pub fn of_mime(mime: &str) -> TypeFilter {
        let base = mime
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if base.starts_with("image/") {
            TypeFilter::Images
        } else if base.starts_with("video/") {
            TypeFilter::Videos
        } else if base.starts_with("audio/") {
            TypeFilter::Audio
        } else if base.starts_with("text/") || DOCUMENT_MIMES.contains(&base.as_str()) {
            TypeFilter::Documents
        } else if ARCHIVE_MIMES.contains(&base.as_str()) {
            TypeFilter::Archives
        } else if base.starts_with("application/vnd.openxmlformats-officedocument.")
            || base.starts_with("application/vnd.ms-")
            || base.starts_with("application/vnd.oasis.opendocument.")
        {
            TypeFilter::Documents
        } else {
            TypeFilter::Other
        }
    }

    /// Whether a file of `mime` passes this filter.
    pub fn matches(self, mime: &str) -> bool {
        self == TypeFilter::All || TypeFilter::of_mime(mime) == self
    }

    /// The value for the `type=` search parameter. `None` for `All`, which sends nothing.
    pub fn param(self) -> Option<&'static str> {
        match self {
            TypeFilter::All => None,
            TypeFilter::Images => Some("image"),
            TypeFilter::Videos => Some("video"),
            TypeFilter::Audio => Some("audio"),
            TypeFilter::Documents => Some("document"),
            TypeFilter::Archives => Some("archive"),
            TypeFilter::Other => Some("other"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferMode {
    Copy,
    Move,
}

impl TransferMode {
    pub fn as_str(self) -> &'static str {
        match self {
            TransferMode::Copy => "copy",
            TransferMode::Move => "move",
        }
    }
}

/// The destructive actions that can stop on a `referenced` 409.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destructive {
    Trash,
    Purge,
}

/// What a `name_taken` retry does with the suggested name.
#[derive(Debug, Clone, PartialEq)]
pub enum ConflictRetry {
    NewFolder { parent: Option<String> },
    Rename { item: ItemRef },
    Move { item: ItemRef, to: Option<String> },
}

/// The folder picker of the move dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderPicker {
    /// The folder the picker shows, or `None` for the drive root.
    pub folder: Option<String>,
    pub path: Vec<PathCrumb>,
    /// The folders inside `folder`, without the items being moved.
    pub folders: Vec<DriveFolder>,
    pub loading: bool,
}

/// The open dialog. At most one is open.
#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    NewFolder {
        parent: Option<String>,
    },
    Rename {
        item: ItemRef,
    },
    /// A `name_taken` reply. Accepting retries with `suggestion`. `resolve_conflict` retries with another name.
    RenameConflict {
        retry: ConflictRetry,
        attempted: String,
        suggestion: Option<String>,
    },
    /// A `referenced` reply. Confirming repeats `action` with `?force=1`.
    ConfirmTrashReferenced {
        action: Destructive,
        items: Vec<ItemRef>,
        refs: Vec<DriveRef>,
    },
    ConfirmPurge {
        items: Vec<ItemRef>,
    },
    MoveTo {
        items: Vec<ItemRef>,
        picker: FolderPicker,
    },
    /// The copy or move dialog. `targets` are the other drives the caller can see.
    Transfer {
        mode: TransferMode,
        items: Vec<ItemRef>,
        targets: Vec<DriveSummary>,
        loading: bool,
    },
}

// ---------------------------------------------------------------------------------------------------------------------
// View structs (snake_case mirrors of the Slint structs each app maps onto)
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    pub folder: DriveFolder,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    pub file: DriveFile,
    /// The file's tags, copied from `file.tags` for the view.
    pub tags: Vec<String>,
    pub selected: bool,
}

/// One folder of the tree beside the browser, nested: the drive root is the top node, and a node's listed folders are its
/// children. A node's children are present only while it is expanded. The shared Tree takes rows, so the native apps
/// flatten this with [`flatten_folder_tree`].
#[derive(Debug, Clone, PartialEq)]
pub struct FolderTreeNode {
    /// The folder, or `None` for the drive root.
    pub folder: Option<String>,
    pub name: String,
    pub expanded: bool,
    /// False when the folder holds no folders: its listed children, or the server's `child_folder_count` before they load.
    pub has_children: bool,
    /// The open folder.
    pub selected: bool,
    /// The folders under this one, in the listing's order. Empty while the node is collapsed.
    pub children: Vec<FolderTreeNode>,
}

/// One row of the folder tree beside the browser, top to bottom, as the Tree draws it (see [`flatten_folder_tree`]).
/// The first row is the drive root (`folder` is `None`).
#[derive(Debug, Clone, PartialEq)]
pub struct FolderTreeRow {
    /// The folder, or `None` for the drive root.
    pub folder: Option<String>,
    pub name: String,
    /// 0 for the root, 1 for its folders, and so on.
    pub depth: usize,
    pub expanded: bool,
    /// False when the folder holds no folders: its listed children, or the server's `child_folder_count` before they load.
    pub has_children: bool,
    /// The open folder.
    pub selected: bool,
}

/// A snapshot of everything the drive page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveView {
    pub drive_id: String,
    pub title: String,
    /// The open folder, or `None` for the root (and for search results, which span the drive).
    pub folder: Option<String>,
    pub path: Vec<PathCrumb>,
    /// The folders of the listing, sorted and filtered.
    pub folders: Vec<FolderRow>,
    /// The files of the listing, sorted and filtered.
    pub files: Vec<FileRow>,
    /// The selected items, in no particular order.
    pub selection: Vec<ItemRef>,
    /// True when `folders` and `files` are search results.
    pub searching: bool,
    pub query: String,
    pub type_filter: TypeFilter,
    pub tag_filter: Option<String>,
    pub available_tags: Vec<String>,
    pub trash: bool,
    pub sort: SortKey,
    pub sort_desc: bool,
    pub view_mode: ViewMode,
    pub usage: u64,
    pub limit: u64,
    /// The server's `limits` from `GET /drives/:id`: the largest file, the part size, and the trash retention.
    pub max_file_bytes: u64,
    pub part_bytes: u64,
    pub trash_retention_days: u64,
    pub permissions: Permissions,
    pub loading: bool,
    /// The error banner. Empty when there is none.
    pub error: String,
    /// A short confirmation, such as "Moved to the trash.". Empty when there is none.
    pub notice: String,
    pub pending: Option<Pending>,
    /// The item in the inspector panel.
    pub inspector: Option<ItemRef>,
    /// The tags of the inspected file; empty when the inspector shows a folder or nothing.
    pub inspector_tags: Vec<String>,
    /// The references of the file last passed to `refs`.
    pub refs: Vec<DriveRef>,
    pub refs_for: Option<String>,
    /// The folder tree beside the browser: the drive root, with the folders listed under it.
    pub tree: FolderTreeNode,
}

// ---------------------------------------------------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------------------------------------------------

struct State {
    drive_id: String,
    title: String,
    usage: u64,
    limit: u64,
    max_file_bytes: u64,
    part_bytes: u64,
    trash_retention_days: u64,
    /// The public URL prefix (the path the app mounts the public file route at). Empty until the app sets it.
    public_base: String,
    permissions: Permissions,
    folder: Option<String>,
    path: Vec<PathCrumb>,
    folders: Vec<DriveFolder>,
    files: Vec<DriveFile>,
    selection: BTreeSet<ItemRef>,
    anchor: Option<ItemRef>,
    query: String,
    type_filter: TypeFilter,
    tag_filter: Option<String>,
    available_tags: Vec<String>,
    trash: bool,
    sort: SortKey,
    sort_desc: bool,
    view_mode: ViewMode,
    loading: bool,
    error: String,
    notice: String,
    pending: Option<Pending>,
    inspector: Option<ItemRef>,
    refs: Vec<DriveRef>,
    refs_for: Option<String>,
    /// Bumped by each listing load. Replies for an older load are ignored.
    list_gen: u64,
    /// Bumped by each folder-picker request.
    picker_gen: u64,
    /// Bumped by each references request.
    refs_gen: u64,
    /// The last plain click: the item and when it happened (ms, from the page's clock). See `register_click`.
    last_click: Option<(ItemRef, u64)>,
    /// The folders under each tree node, keyed by the parent (`None` is the drive root). A node not here is not listed
    /// yet, and shows a chevron until it is.
    tree_children: BTreeMap<Option<String>, Vec<DriveFolder>>,
    /// The folders the tree has expanded. The drive root is always open.
    tree_expanded: BTreeSet<String>,
    /// The tree parents (`None` is the drive root) whose folders a finished mutation changed. The next load lists them again.
    tree_stale: BTreeSet<Option<String>>,
}

/// Two clicks on one item this close together (ms) are a double click.
const DOUBLE_CLICK_MS: u64 = 500;

/// The inspector follows the selection: one selected item is inspected, anything else (none, or several) shows the
/// folder summary. A change drops the references of the old item.
fn follow_selection(s: &mut State) {
    let next = if s.selection.len() == 1 {
        s.selection.iter().next().cloned()
    } else {
        None
    };
    if next != s.inspector {
        s.inspector = next;
        s.refs.clear();
        s.refs_for = None;
    }
}

impl State {
    fn blank(drive_id: String, title: String) -> Self {
        Self {
            // The caller's display name, until the drive's detail reply names it. The raw drive id is never shown.
            title,
            drive_id,
            usage: 0,
            limit: 0,
            max_file_bytes: 0,
            part_bytes: 0,
            trash_retention_days: 0,
            public_base: String::new(),
            permissions: Permissions::default(),
            folder: None,
            path: Vec::new(),
            folders: Vec::new(),
            files: Vec::new(),
            selection: BTreeSet::new(),
            anchor: None,
            query: String::new(),
            type_filter: TypeFilter::All,
            tag_filter: None,
            available_tags: Vec::new(),
            trash: false,
            sort: SortKey::Name,
            sort_desc: false,
            view_mode: ViewMode::Grid,
            loading: false,
            error: String::new(),
            notice: String::new(),
            pending: None,
            inspector: None,
            refs: Vec::new(),
            refs_for: None,
            list_gen: 0,
            picker_gen: 0,
            refs_gen: 0,
            last_click: None,
            tree_children: BTreeMap::new(),
            tree_expanded: BTreeSet::new(),
            tree_stale: BTreeSet::new(),
        }
    }
}

/// Batch bookkeeping for the move requests: the last reply runs `done` with every failure.
type BatchDone = Box<dyn FnOnce(&DriveController, Vec<(ItemRef, DriveError)>) + Send>;

struct Batch {
    remaining: usize,
    failures: Vec<(ItemRef, DriveError)>,
    done: Option<BatchDone>,
}

/// The Drive page state machine. Clone it freely: every clone shares the same state.
#[derive(Clone)]
pub struct DriveController {
    transport: Arc<dyn DriveTransport>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<State>>,
    downloads: DownloadQueue,
    /// The app's upload queue, set by [`DriveController::set_upload_queue`]. Uploads fail until it is set.
    uploads: Arc<Mutex<Option<upload::UploadQueue>>>,
    /// Thumbnail backfill attempts per file id (see [`DriveController::backfill_thumb`]).
    thumb_tries: Arc<Mutex<BTreeMap<String, u8>>>,
}

/// Files larger than this are not downloaded to make their thumbnail.
const THUMB_BACKFILL_MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Backfill attempts per file before it is given up.
const THUMB_BACKFILL_TRIES: u8 = 3;
/// Serializes thumbnail backfills across the process (see `DriveController::backfill_thumb`).
#[cfg(not(target_arch = "wasm32"))]
static BACKFILL_GATE: Mutex<()> = Mutex::new(());

impl DriveController {
    /// `drive_id` is the drive's id, such as `"user:<uuid>"`. `title` is the drive's display name, shown on the tree's root
    /// row until the detail reply names it. `on_change` runs after every state change, on whichever thread made it.
    /// `downloads` is the app's download queue, shared so its downloads outlive the page. The page starts empty: call
    /// [`DriveController::load`] to fill it.
    pub fn new(
        transport: Arc<dyn DriveTransport>,
        drive_id: impl Into<String>,
        title: impl Into<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
        downloads: DownloadQueue,
    ) -> Self {
        Self {
            transport,
            on_change,
            state: Arc::new(Mutex::new(State::blank(drive_id.into(), title.into()))),
            downloads,
            uploads: Arc::new(Mutex::new(None)),
            thumb_tries: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// Sets the app's upload queue, which [`DriveController::upload_paths`] adds to. Call it once the queue is built.
    pub fn set_upload_queue(&self, queue: upload::UploadQueue) {
        *self
            .uploads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(queue);
    }

    /// A snapshot of everything the page shows.
    pub fn view(&self) -> DriveView {
        self.read(build_view)
    }

    /// The drive's id.
    pub fn drive_id(&self) -> String {
        self.read(|s| s.drive_id.clone())
    }

    // --- Plumbing ---------------------------------------------------------------------------------------------------

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Reads the state without notifying.
    fn read<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        let guard = self.lock();
        f(&guard)
    }

    /// Mutates the state, releases the lock, then notifies. `f` must not call the transport.
    fn update<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        let result = {
            let mut guard = self.lock();
            f(&mut guard)
        };
        (self.on_change)();
        result
    }

    /// Sets the error banner.
    /// Shows `message` as the page's error, for a failure the host found itself.
    pub fn report(&self, message: impl Into<String>) {
        self.fail(message);
    }

    fn fail(&self, message: impl Into<String>) {
        let message = message.into();
        self.update(move |s| s.error = message);
    }

    /// Checks a permission. Sets the error and returns false when it is not granted.
    fn require(&self, what: &str, needed: fn(&Permissions) -> bool) -> bool {
        let granted = self.read(|s| needed(&s.permissions));
        if !granted {
            self.fail(format!("You don't have permission to {what}."));
        }
        granted
    }

    /// Sends a request. `reply` runs on whichever thread the transport answers on, with no lock held.
    fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        reply: impl FnOnce(&DriveController, Result<Value, DriveError>) + Send + 'static,
    ) {
        let ctl = self.clone();
        self.transport.request(
            method,
            path,
            body,
            Box::new(move |res: Result<Value, DriveError>| reply(&ctl, res)),
        );
    }

    /// Sends one `PATCH` per job and runs `done` once after the last reply, with every failure.
    fn run_batch(&self, jobs: Vec<(ItemRef, String, Value)>, done: BatchDone) {
        if jobs.is_empty() {
            done(self, Vec::new());
            return;
        }
        let batch = Arc::new(Mutex::new(Batch {
            remaining: jobs.len(),
            failures: Vec::new(),
            done: Some(done),
        }));
        for (item, path, body) in jobs {
            let ctl = self.clone();
            let batch = Arc::clone(&batch);
            self.transport.request(
                "PATCH",
                &path,
                Some(body),
                Box::new(move |res: Result<Value, DriveError>| {
                    let finished = {
                        let mut b = batch
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if let Err(e) = res {
                            b.failures.push((item, e));
                        }
                        b.remaining -= 1;
                        if b.remaining == 0 {
                            let failures = std::mem::take(&mut b.failures);
                            b.done.take().map(|done| (done, failures))
                        } else {
                            None
                        }
                    };
                    if let Some((done, failures)) = finished {
                        done(&ctl, failures);
                    }
                }),
            );
        }
    }

    fn selected_items(&self) -> Vec<ItemRef> {
        self.read(|s| s.selection.iter().cloned().collect())
    }

    /// Replaces the listing after a mutation: the selection is cleared and the page reloads. `stale` are the tree parents
    /// the mutation changed (see [`State::tree_stale`]).
    fn settle(
        &self,
        res: Result<Value, DriveError>,
        retry: ConflictRetry,
        attempted: String,
        notice: &'static str,
        stale: Vec<Option<String>>,
    ) {
        match res {
            Ok(_) => {
                self.update(|s| {
                    s.pending = None;
                    s.selection.clear();
                    s.anchor = None;
                    s.error.clear();
                    s.notice = notice.to_owned();
                    s.tree_stale.extend(stale);
                });
                self.load();
            }
            Err(e) if e.is_name_taken() => {
                self.update(|s| {
                    s.pending = Some(Pending::RenameConflict {
                        retry,
                        attempted,
                        suggestion: e.suggestion.clone(),
                    });
                    s.error.clear();
                });
            }
            Err(e) => self.update(|s| s.error = e.message),
        }
    }

    /// The reply of a request that changes one thing and has no conflict to open. `stale` are the tree parents it changed.
    fn after_simple(
        &self,
        res: Result<Value, DriveError>,
        notice: &'static str,
        stale: Vec<Option<String>>,
    ) {
        match res {
            Ok(_) => {
                self.update(|s| {
                    s.error.clear();
                    s.notice = notice.to_owned();
                    s.tree_stale.extend(stale);
                });
                self.load();
            }
            Err(e) => self.update(|s| s.error = e.message),
        }
    }

    // --- Listing ----------------------------------------------------------------------------------------------------

    /// Fetches the drive's usage and permissions, and the open folder or the search results.
    pub fn load(&self) {
        let (generation, search, listing, detail, tree) = self.update(|s| {
            s.list_gen += 1;
            s.loading = true;
            // The open folder's listing refreshes its own children (`after_listing`), and an expanded folder is listed when
            // it is expanded (`tree_toggle`). So the tree lists only what a mutation changed, and the root while it is
            // unknown. Listing every expanded folder on each load made navigation wait on one request per folder.
            let mut tree = std::mem::take(&mut s.tree_stale);
            if !s.tree_children.contains_key(&None::<String>) {
                tree.insert(None);
            }
            (
                s.list_gen,
                searching(s),
                listing_path(s),
                format!("/drives/{}", enc(&s.drive_id)),
                tree,
            )
        });
        self.send("GET", &detail, None, move |ctl, res| {
            ctl.after_detail(generation, res)
        });
        self.send("GET", &listing, None, move |ctl, res| {
            ctl.after_listing(generation, search, res)
        });
        self.fetch_tree(tree.into_iter().collect());
    }

    /// Reloads the page. Same as [`DriveController::load`].
    pub fn refresh(&self) {
        self.load();
    }

    /// Expands or collapses a folder of the tree. Expanding lists its folders again. The drive root is always open.
    pub fn tree_toggle(&self, folder: Option<String>, expanded: bool) {
        let Some(id) = folder else {
            return;
        };
        self.update(|s| {
            if expanded {
                s.tree_expanded.insert(id.clone());
            } else {
                s.tree_expanded.remove(&id);
            }
        });
        if expanded {
            self.fetch_tree(vec![Some(id)]);
        }
    }

    /// Brings the folder tree's open nodes in line with `expanded`, the list the shared Tree reports (the ids of its open
    /// rows). Each folder whose state changed goes through [`Self::tree_toggle`]. The drive root (`""`) is always open and
    /// is skipped.
    pub fn tree_set_expanded(&self, expanded: &[String]) {
        let wanted: BTreeSet<&str> = expanded
            .iter()
            .map(String::as_str)
            .filter(|id| !id.is_empty())
            .collect();
        let current: BTreeSet<String> = self.read(|s| s.tree_expanded.clone());
        for id in wanted.iter().filter(|id| !current.contains(**id)) {
            self.tree_toggle(Some((*id).to_owned()), true);
        }
        for id in current.iter().filter(|id| !wanted.contains(id.as_str())) {
            self.tree_toggle(Some(id.clone()), false);
        }
    }

    /// Lists the folders under each of `parents` (`None` is the drive root) for the tree. Each reply replaces that node's
    /// children.
    fn fetch_tree(&self, parents: Vec<Option<String>>) {
        let drive = self.drive_id();
        for parent in parents {
            let path = list_path(&drive, parent.as_deref(), false);
            self.send("GET", &path, None, move |ctl, res| {
                ctl.after_tree(parent, res)
            });
        }
    }

    fn after_tree(&self, parent: Option<String>, res: Result<Value, DriveError>) {
        // A failed listing leaves the node as it was. The page's own listing reports its errors.
        let Ok(list) = res.and_then(parse::<ListResponse>) else {
            return;
        };
        self.update(|s| {
            s.tree_children.insert(parent, list.folders);
        });
    }

    fn after_detail(&self, generation: u64, res: Result<Value, DriveError>) {
        self.update(|s| {
            if s.list_gen != generation {
                return;
            }
            match res {
                Ok(value) => apply_detail(s, &value),
                Err(e) => s.error = e.message,
            }
        });
    }

    fn after_listing(&self, generation: u64, search: bool, res: Result<Value, DriveError>) {
        let parsed: Result<Listing, DriveError> = res.and_then(|value| {
            if search {
                parse::<SearchResponse>(value).map(|r| (r.folders, r.files, Vec::new()))
            } else {
                parse::<ListResponse>(value).map(|r| (r.folders, r.files, r.path))
            }
        });
        self.update(|s| {
            if s.list_gen != generation {
                return;
            }
            s.loading = false;
            match parsed {
                Ok((folders, files, crumbs)) => {
                    let present: BTreeSet<ItemRef> = folders
                        .iter()
                        .map(|f| ItemRef::Folder(f.id.clone()))
                        .chain(files.iter().map(|f| ItemRef::File(f.id.clone())))
                        .collect();
                    s.selection.retain(|item| present.contains(item));
                    // A folder listing gives the tree the open folder's children, and the path opens its ancestors.
                    if !search && !s.trash {
                        s.tree_children.insert(s.folder.clone(), folders.clone());
                        s.tree_expanded.extend(crumbs.iter().map(|c| c.id.clone()));
                    }
                    s.folders = folders;
                    s.files = files;
                    // Search and the trash have no folder path. A folder listing starts at the root.
                    s.path = if search || s.trash {
                        Vec::new()
                    } else {
                        root_path(&s.title, crumbs)
                    };
                    s.error.clear();
                }
                Err(e) => s.error = e.message,
            }
        });
        // The ancestors the path just expanded are not listed in the tree yet.
        let missing = self.read(tree_missing);
        self.fetch_tree(missing);
    }

    /// Opens a folder (`None` is the root). The search, type and tag filters are cleared, and the selection too.
    pub fn open_folder(&self, folder: Option<String>) {
        self.update(|s| {
            s.folder = folder;
            s.query.clear();
            s.type_filter = TypeFilter::All;
            s.tag_filter = None;
            s.selection.clear();
            s.anchor = None;
            s.inspector = None;
        });
        self.load();
    }

    /// Goes to the parent of the open folder, or to the root when the parent is not on `path`.
    pub fn up(&self) {
        let target = self.read(|s| -> Option<Option<String>> {
            let current = s.folder.as_ref()?;
            let index = s.path.iter().position(|c| c.id.as_ref() == Some(current));
            Some(match index {
                None | Some(0) => None,
                Some(i) => s.path[i - 1].id.clone(),
            })
        });
        if let Some(parent) = target {
            self.open_folder(parent);
        }
    }

    /// Goes to breadcrumb `index` of `path`.
    pub fn crumb(&self, index: usize) {
        let target = self.read(|s| s.path.get(index).map(|c| c.id.clone()));
        if let Some(folder) = target {
            self.open_folder(folder);
        }
    }

    /// Sets the search text. The server searches the whole drive. In the trash the text filters the listing instead.
    /// The caller debounces keystrokes.
    pub fn search(&self, query: &str) {
        let query = query.trim().to_owned();
        self.change_listing(move |s| {
            if s.query == query {
                false
            } else {
                s.query = query;
                true
            }
        });
    }

    pub fn set_type_filter(&self, filter: TypeFilter) {
        self.change_listing(move |s| {
            let changed = s.type_filter != filter;
            s.type_filter = filter;
            changed
        });
    }

    /// Filters by tag. Tags are only searched on the server, so this does nothing in the trash.
    pub fn set_tag_filter(&self, tag: Option<String>) {
        self.change_listing(move |s| {
            let changed = s.tag_filter != tag;
            s.tag_filter = tag;
            changed
        });
    }

    fn change_listing(&self, change: impl FnOnce(&mut State) -> bool) {
        let changed = self.update(change);
        if changed {
            self.load();
        }
    }

    /// Shows the trash, or leaves it. Either way the page returns to the root.
    pub fn toggle_trash(&self) {
        self.update(|s| {
            s.trash = !s.trash;
            s.folder = None;
            s.path.clear();
            s.selection.clear();
            s.anchor = None;
            s.inspector = None;
        });
        self.load();
    }

    pub fn set_sort(&self, sort: SortKey, descending: bool) {
        self.update(|s| {
            s.sort = sort;
            s.sort_desc = descending;
        });
    }

    pub fn set_view_mode(&self, mode: ViewMode) {
        self.update(|s| s.view_mode = mode);
    }

    /// The tags the drive can use. The app supplies them, since the listing does not carry the tag set.
    pub fn set_available_tags(&self, tags: Vec<String>) {
        self.update(|s| s.available_tags = tags);
    }

    pub fn clear_error(&self) {
        self.update(|s| s.error.clear());
    }

    // --- Selection --------------------------------------------------------------------------------------------------

    /// Selects only `item`.
    pub fn select(&self, item: ItemRef) {
        self.update(|s| {
            s.selection.clear();
            s.selection.insert(item.clone());
            s.anchor = Some(item);
            follow_selection(s);
        });
    }

    /// Adds `item` to the selection, or removes it when it is selected.
    pub fn toggle(&self, item: ItemRef) {
        self.update(|s| {
            if !s.selection.remove(&item) {
                s.selection.insert(item.clone());
            }
            s.anchor = Some(item);
            follow_selection(s);
        });
    }

    /// Selects every visible item from the anchor to `item`, in display order. Without an anchor this is `select`.
    pub fn range_select(&self, item: ItemRef) {
        self.update(|s| {
            let order = visible_order(s);
            let anchor_index = s
                .anchor
                .as_ref()
                .and_then(|a| order.iter().position(|x| *x == *a));
            let target_index = order.iter().position(|x| *x == item);
            match (anchor_index, target_index) {
                (Some(a), Some(b)) => {
                    s.selection.clear();
                    for x in &order[a.min(b)..=a.max(b)] {
                        s.selection.insert(x.clone());
                    }
                }
                _ => {
                    s.selection.clear();
                    s.selection.insert(item.clone());
                    s.anchor = Some(item);
                }
            }
            follow_selection(s);
        });
    }

    pub fn select_all(&self) {
        self.update(|s| {
            let order = visible_order(s);
            s.anchor = order.first().cloned();
            s.selection = order.into_iter().collect();
            follow_selection(s);
        });
    }

    pub fn clear_selection(&self) {
        self.update(|s| {
            s.selection.clear();
            s.anchor = None;
            follow_selection(s);
        });
    }

    /// Records a plain click on `item` at `at_ms` (the page's clock, in milliseconds) and reports whether it completes a
    /// double click: the same item clicked again within `DOUBLE_CLICK_MS`. A double click clears the record, so a third
    /// click starts over. The page calls this on every plain click and opens the item on `true`. It does not use the
    /// toolkit's own double-click, because each click rebuilds the listing's cells and that state is lost.
    pub fn register_click(&self, item: &ItemRef, at_ms: u64) -> bool {
        let mut s = self.lock();
        let double = matches!(&s.last_click, Some((prev, at)) if prev == item && at_ms.saturating_sub(*at) <= DOUBLE_CLICK_MS);
        s.last_click = if double {
            None
        } else {
            Some((item.clone(), at_ms))
        };
        double
    }

    /// Opens the inspector on `item`, or closes it with `None`.
    pub fn inspect(&self, item: Option<ItemRef>) {
        self.update(|s| {
            s.inspector = item;
            s.refs.clear();
            s.refs_for = None;
        });
    }

    /// Closes the open dialog without doing anything.
    pub fn close_pending(&self) {
        self.update(|s| s.pending = None);
    }

    // --- New folder and rename --------------------------------------------------------------------------------------

    /// Opens the new folder dialog in the open folder.
    pub fn open_new_folder(&self) {
        self.update(|s| {
            s.pending = Some(Pending::NewFolder {
                parent: s.folder.clone(),
            });
            s.error.clear();
        });
    }

    /// Creates a folder named `name` in the open folder (or in the dialog's folder). A taken name opens the conflict
    /// dialog with the suggestion.
    pub fn new_folder(&self, name: &str) {
        if !self.require("create folders", Permissions::can_folder_create) {
            return;
        }
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.fail("Enter a folder name.");
            return;
        }
        let parent = self.read(|s| match &s.pending {
            Some(Pending::NewFolder { parent }) => parent.clone(),
            _ => s.folder.clone(),
        });
        self.send_new_folder(parent, name);
    }

    fn send_new_folder(&self, parent: Option<String>, name: String) {
        let path = format!("/drives/{}/folders", enc(&self.drive_id()));
        let body = json!({"parent": parent, "name": name});
        let stale = vec![parent.clone()];
        let retry = ConflictRetry::NewFolder { parent };
        self.send("POST", &path, Some(body), move |ctl, res| {
            ctl.settle(res, retry, name, "Folder created.", stale)
        });
    }

    pub fn open_rename(&self, item: ItemRef) {
        self.update(|s| {
            s.pending = Some(Pending::Rename { item });
            s.error.clear();
        });
    }

    /// Renames `item` to `name`. A taken name opens the conflict dialog with the suggestion.
    pub fn rename(&self, item: ItemRef, name: &str) {
        if !self.require("rename", Permissions::can_rename) {
            return;
        }
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.fail("Enter a name.");
            return;
        }
        self.send_rename(item, name);
    }

    fn send_rename(&self, item: ItemRef, name: String) {
        let path = item_path(&self.drive_id(), &item);
        let body = json!({"name": name});
        let stale = self.read(|s| tree_parents(s, std::slice::from_ref(&item)));
        let retry = ConflictRetry::Rename { item };
        self.send("PATCH", &path, Some(body), move |ctl, res| {
            ctl.settle(res, retry, name, "Renamed.", stale)
        });
    }

    // --- Name conflicts ---------------------------------------------------------------------------------------------

    /// Retries the open conflict with its suggested name.
    pub fn accept_conflict(&self) {
        let suggestion = self.read(|s| match &s.pending {
            Some(Pending::RenameConflict {
                suggestion: Some(name),
                ..
            }) => Some(name.clone()),
            _ => None,
        });
        match suggestion {
            Some(name) => self.resolve_conflict(&name),
            None => self.fail("Enter a different name."),
        }
    }

    /// Retries the open conflict with `name`, which the user typed.
    pub fn resolve_conflict(&self, name: &str) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.fail("Enter a name.");
            return;
        }
        let Some(retry) = self.read(|s| match &s.pending {
            Some(Pending::RenameConflict { retry, .. }) => Some(retry.clone()),
            _ => None,
        }) else {
            return;
        };
        let needed: fn(&Permissions) -> bool = match &retry {
            ConflictRetry::NewFolder { .. } => Permissions::can_folder_create,
            ConflictRetry::Rename { .. } => Permissions::can_rename,
            ConflictRetry::Move { .. } => Permissions::can_move,
        };
        if !self.require("rename or move this item", needed) {
            return;
        }
        match retry {
            ConflictRetry::NewFolder { parent } => self.send_new_folder(parent, name),
            ConflictRetry::Rename { item } => self.send_rename(item, name),
            ConflictRetry::Move { item, to } => self.retry_move(item, to, name),
        }
    }

    // --- Uploads ----------------------------------------------------------------------------------------------------

    /// Uploads `paths` into the open folder. A file is queued as it is. A folder becomes a folder of its own name in
    /// the open folder: it is created on the drive (empty ones too), its subfolders are created under it, and every file
    /// is queued into its matching folder. The paths may mix files and folders, so a drop can pass them as they come.
    /// A folder's files are queued only after the folder exists. A taken folder name gets the server's suggestion.
    /// Once everything is created or queued, the page reloads and says how many files were queued (or the first failure).
    pub fn upload_paths(&self, paths: Vec<PathBuf>) {
        if !self.require("upload files", Permissions::can_upload) {
            return;
        }
        let Some(queue) = self.upload_queue() else {
            self.fail("Uploads are not available.");
            return;
        };
        if paths.iter().any(|p| p.is_dir())
            && !self.require("create folders", Permissions::can_folder_create)
        {
            return;
        }
        let folder = self.read(|s| s.folder.clone());
        // The walk holds one count of its own until every path is handled, so it cannot finish early.
        let walk = Arc::new(Mutex::new(Walk::default()));
        lock_walk(&walk).pending = 1;
        for path in paths {
            if path.is_dir() {
                self.upload_folder(&walk, &queue, folder.clone(), path);
            } else if path.is_file() {
                self.queue_file(&walk, &queue, folder.clone(), path);
            } else {
                let message = format!("{}: not a file or folder.", path.display());
                lock_walk(&walk).failures.push(message);
            }
        }
        self.upload_end(&walk, None);
    }

    fn upload_queue(&self) -> Option<upload::UploadQueue> {
        self.uploads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Queues one file into `folder_id` (`None` for the root).
    fn queue_file(
        &self,
        walk: &Arc<Mutex<Walk>>,
        queue: &upload::UploadQueue,
        folder_id: Option<String>,
        path: PathBuf,
    ) {
        lock_walk(walk).files += 1;
        queue.enqueue(self.drive_id(), folder_id, path);
    }

    /// Creates the folder at `path` under `parent`, then queues its contents once the server has made it.
    fn upload_folder(
        &self,
        walk: &Arc<Mutex<Walk>>,
        queue: &upload::UploadQueue,
        parent: Option<String>,
        path: PathBuf,
    ) {
        Self::walk_begin(walk);
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            self.upload_end(walk, Some(format!("{}: no folder name.", path.display())));
            return;
        };
        self.create_upload_folder(walk, queue, parent, name, path, true);
    }

    /// One `POST` of a folder for [`DriveController::upload_folder`]. A taken name is retried once with the server's
    /// suggestion; the request counts once in `walk` either way.
    fn create_upload_folder(
        &self,
        walk: &Arc<Mutex<Walk>>,
        queue: &upload::UploadQueue,
        parent: Option<String>,
        name: String,
        path: PathBuf,
        may_retry: bool,
    ) {
        let request = format!("/drives/{}/folders", enc(&self.drive_id()));
        let body = json!({"parent": parent.clone(), "name": name});
        let ctl = self.clone();
        let walk = walk.clone();
        let queue = queue.clone();
        self.send("POST", &request, Some(body), move |_, res| {
            let error = match res.and_then(parse::<FolderReply>) {
                Ok(reply) => {
                    // The folder is new under `parent`: that parent's children changed, so the tree lists them again.
                    ctl.update(|s| s.tree_stale.insert(parent));
                    ctl.queue_folder_contents(&walk, &queue, Some(reply.folder.id), &path);
                    ctl.upload_end(&walk, None);
                    return;
                }
                Err(error) => error,
            };
            match error.suggestion.clone() {
                Some(suggestion) if may_retry && error.is_name_taken() => {
                    ctl.create_upload_folder(&walk, &queue, parent, suggestion, path, false);
                }
                _ => {
                    let message = format!("{}: {}", path.display(), error.message);
                    ctl.upload_end(&walk, Some(message));
                }
            }
        });
    }

    /// Queues the files of `dir` into `folder_id` and starts the upload of each subfolder under it. Symbolic links are
    /// skipped. An unreadable entry is recorded as a failure and the rest still go ahead.
    fn queue_folder_contents(
        &self,
        walk: &Arc<Mutex<Walk>>,
        queue: &upload::UploadQueue,
        folder_id: Option<String>,
        dir: &Path,
    ) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                lock_walk(walk)
                    .failures
                    .push(format!("{}: {error}", dir.display()));
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    lock_walk(walk)
                        .failures
                        .push(format!("{}: {error}", dir.display()));
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    lock_walk(walk)
                        .failures
                        .push(format!("{}: {error}", entry.path().display()));
                    continue;
                }
            };
            let path = entry.path();
            if file_type.is_dir() {
                self.upload_folder(walk, queue, folder_id.clone(), path);
            } else if file_type.is_file() {
                self.queue_file(walk, queue, folder_id.clone(), path);
            }
        }
    }

    /// Ends one request of an upload walk, recording its failure. The last one to end reloads the page and sets the notice
    /// or the error.
    fn upload_end(&self, walk: &Arc<Mutex<Walk>>, failure: Option<String>) {
        let finished = {
            let mut w = lock_walk(walk);
            if let Some(message) = failure {
                w.failures.push(message);
            }
            w.pending -= 1;
            (w.pending == 0).then(|| (w.files, w.failures.clone()))
        };
        if let Some((files, failures)) = finished {
            self.update(|s| match failures.first() {
                None => s.notice = format!("Queued {files} file(s) for upload."),
                Some(first) => {
                    s.error = format!("{} upload step(s) failed: {first}", failures.len());
                }
            });
            self.load();
        }
    }

    // --- Move -------------------------------------------------------------------------------------------------------

    /// Opens the move dialog on the selection, at the root.
    pub fn open_move_to(&self) {
        if !self.require("move items", Permissions::can_move) {
            return;
        }
        if self.read(|s| s.trash) {
            self.fail("Restore items before moving them.");
            return;
        }
        let items = self.selected_items();
        if items.is_empty() {
            self.fail("Select something to move first.");
            return;
        }
        self.update(|s| {
            s.pending = Some(Pending::MoveTo {
                items,
                picker: FolderPicker {
                    folder: None,
                    path: Vec::new(),
                    folders: Vec::new(),
                    loading: true,
                },
            });
            s.error.clear();
        });
        self.move_picker(None);
    }

    /// Browses the move dialog's folder picker to `folder` (`None` is the root).
    pub fn move_picker(&self, folder: Option<String>) {
        let started = self.update(|s| {
            if !matches!(s.pending, Some(Pending::MoveTo { .. })) {
                return None;
            }
            s.picker_gen += 1;
            if let Some(Pending::MoveTo { picker, .. }) = &mut s.pending {
                picker.folder = folder.clone();
                picker.loading = true;
            }
            Some((s.picker_gen, s.drive_id.clone()))
        });
        let Some((generation, drive)) = started else {
            return;
        };
        let path = list_path(&drive, folder.as_deref(), false);
        self.send("GET", &path, None, move |ctl, res| {
            ctl.after_picker(generation, res)
        });
    }

    fn after_picker(&self, generation: u64, res: Result<Value, DriveError>) {
        let parsed = res.and_then(parse::<ListResponse>);
        self.update(|s| {
            if s.picker_gen != generation {
                return;
            }
            if let Some(Pending::MoveTo { items, picker }) = &mut s.pending {
                picker.loading = false;
                match parsed {
                    Ok(list) => {
                        picker.path = root_path(&s.title, list.path);
                        picker.folders = list
                            .folders
                            .into_iter()
                            .filter(|f| !items.contains(&ItemRef::Folder(f.id.clone())))
                            .collect();
                    }
                    Err(e) => s.error = e.message,
                }
            }
        });
    }

    /// Moves the dialog's items into `folder` (`None` is the root). Each item is one `PATCH`. A taken name opens the
    /// conflict dialog for the first such item. Its suggestion can then be accepted.
    pub fn move_to(&self, folder: Option<String>) {
        if !self.require("move items", Permissions::can_move) {
            return;
        }
        let Some(items) = self.read(|s| match &s.pending {
            Some(Pending::MoveTo { items, .. }) if !items.is_empty() => Some(items.clone()),
            _ => None,
        }) else {
            self.fail("Choose items to move first.");
            return;
        };
        let drive = self.drive_id();
        let jobs: Vec<(ItemRef, String, Value)> = items
            .iter()
            .map(|item| {
                let (path, body) = move_request(&drive, item, folder.as_deref(), None);
                (item.clone(), path, body)
            })
            .collect();
        let stale = self.read(|s| move_parents(s, &items, &folder));
        let done: BatchDone = Box::new(
            move |ctl: &DriveController, failures: Vec<(ItemRef, DriveError)>| {
                ctl.after_move(folder, failures, stale)
            },
        );
        self.run_batch(jobs, done);
    }

    fn after_move(
        &self,
        to: Option<String>,
        failures: Vec<(ItemRef, DriveError)>,
        stale: Vec<Option<String>>,
    ) {
        self.update(|s| s.tree_stale.extend(stale));
        let other = failures
            .iter()
            .find(|(_, e)| !e.is_name_taken())
            .map(|(_, e)| e.message.clone());
        let conflict = failures.into_iter().find(|(_, e)| e.is_name_taken());
        match conflict {
            Some((item, err)) => {
                self.update(|s| {
                    let attempted = name_of(s, &item);
                    s.pending = Some(Pending::RenameConflict {
                        retry: ConflictRetry::Move { item, to },
                        attempted,
                        suggestion: err.suggestion,
                    });
                    s.error = other.unwrap_or_default();
                    s.selection.clear();
                    s.anchor = None;
                });
            }
            None => {
                self.update(|s| {
                    s.pending = None;
                    s.selection.clear();
                    s.anchor = None;
                    s.error = other.unwrap_or_default();
                });
            }
        }
        self.load();
    }

    fn retry_move(&self, item: ItemRef, to: Option<String>, name: String) {
        let drive = self.drive_id();
        let (path, body) = move_request(&drive, &item, to.as_deref(), Some(name.as_str()));
        let stale = self.read(|s| move_parents(s, std::slice::from_ref(&item), &to));
        let retry = ConflictRetry::Move { item, to };
        self.send("PATCH", &path, Some(body), move |ctl, res| {
            ctl.settle(res, retry, name, "Moved.", stale)
        });
    }

    // --- Trash, restore, purge --------------------------------------------------------------------------------------

    /// Moves the selection to the trash. A `referenced` reply opens the confirmation. `force` skips that check, as
    /// `confirm_referenced` does.
    pub fn trash(&self, force: bool) {
        if !self.require("move items to the trash", Permissions::can_trash) {
            return;
        }
        if self.read(|s| s.trash) {
            self.fail("Items in the trash can only be restored or purged.");
            return;
        }
        let items = self.selected_items();
        if items.is_empty() {
            self.fail("Select something to move to the trash first.");
            return;
        }
        self.run_bulk(Destructive::Trash, items, force);
    }

    /// Restores the selection from the trash.
    pub fn restore(&self) {
        if !self.require("restore items", Permissions::can_restore) {
            return;
        }
        let items = self.selected_items();
        if items.is_empty() {
            self.fail("Select something to restore first.");
            return;
        }
        let path = format!("/drives/{}/restore", enc(&self.drive_id()));
        let stale = self.read(|s| tree_parents(s, &items));
        self.bulk_request("POST", &path, &items, move |ctl, res| {
            ctl.after_simple(res, "Restored.", stale)
        });
    }

    /// Opens the confirmation for deleting the selection permanently.
    pub fn purge(&self) {
        if !self.require("delete items permanently", Permissions::can_purge) {
            return;
        }
        let items = self.selected_items();
        if items.is_empty() {
            self.fail("Select something to delete first.");
            return;
        }
        self.update(|s| {
            s.pending = Some(Pending::ConfirmPurge { items });
            s.error.clear();
        });
    }

    /// Deletes the items of the purge confirmation permanently.
    pub fn confirm_purge(&self) {
        if !self.require("delete items permanently", Permissions::can_purge) {
            return;
        }
        let Some(items) = self.read(|s| match &s.pending {
            Some(Pending::ConfirmPurge { items }) => Some(items.clone()),
            _ => None,
        }) else {
            return;
        };
        self.run_bulk(Destructive::Purge, items, false);
    }

    /// Repeats the referenced action with `?force=1`, after the user confirmed.
    pub fn confirm_referenced(&self) {
        let Some((action, items)) = self.read(|s| match &s.pending {
            Some(Pending::ConfirmTrashReferenced { action, items, .. }) => {
                Some((*action, items.clone()))
            }
            _ => None,
        }) else {
            return;
        };
        let needed: fn(&Permissions) -> bool = match action {
            Destructive::Trash => Permissions::can_trash,
            Destructive::Purge => Permissions::can_purge,
        };
        if !self.require("delete this item", needed) {
            return;
        }
        self.run_bulk(action, items, true);
    }

    fn run_bulk(&self, action: Destructive, items: Vec<ItemRef>, force: bool) {
        let drive = enc(&self.drive_id());
        let suffix = if force { "?force=1" } else { "" };
        let (method, path, notice) = match action {
            Destructive::Trash => (
                "POST",
                format!("/drives/{drive}/trash{suffix}"),
                "Moved to the trash.",
            ),
            Destructive::Purge => (
                "DELETE",
                format!("/drives/{drive}/purge{suffix}"),
                "Deleted permanently.",
            ),
        };
        let (files, folders) = split_ids(&items);
        let body = json!({"files": files, "folders": folders});
        let stale = self.read(|s| tree_parents(s, &items));
        self.send(method, &path, Some(body), move |ctl, res| {
            ctl.after_bulk(action, items, res, notice, stale)
        });
    }

    fn after_bulk(
        &self,
        action: Destructive,
        items: Vec<ItemRef>,
        res: Result<Value, DriveError>,
        notice: &'static str,
        stale: Vec<Option<String>>,
    ) {
        match res {
            Ok(_) => {
                self.update(|s| {
                    s.pending = None;
                    s.selection.clear();
                    s.anchor = None;
                    s.inspector = None;
                    s.error.clear();
                    s.notice = notice.to_owned();
                    s.tree_stale.extend(stale);
                });
                self.load();
            }
            Err(e) if e.is_referenced() => {
                self.update(|s| {
                    s.pending = Some(Pending::ConfirmTrashReferenced {
                        action,
                        items,
                        refs: e.refs.to_vec(),
                    });
                    s.error.clear();
                });
            }
            Err(e) => self.update(|s| s.error = e.message),
        }
    }

    fn bulk_request(
        &self,
        method: &str,
        path: &str,
        items: &[ItemRef],
        reply: impl FnOnce(&DriveController, Result<Value, DriveError>) + Send + 'static,
    ) {
        let (files, folders) = split_ids(items);
        self.send(
            method,
            path,
            Some(json!({"files": files, "folders": folders})),
            reply,
        );
    }

    // --- Tags, sharing, links ---------------------------------------------------------------------------------------

    /// Replaces the tags of file `file_id`.
    pub fn set_tags(&self, file_id: &str, tags: Vec<String>) {
        if !self.require("change tags", Permissions::can_tag) {
            return;
        }
        let path = format!("/drives/{}/files/{}", enc(&self.drive_id()), enc(file_id));
        self.send("PATCH", &path, Some(json!({"tags": tags})), |ctl, res| {
            ctl.after_simple(res, "Tags saved.", Vec::new())
        });
    }

    /// Makes file `file_id` public or private.
    pub fn set_public(&self, file_id: &str, public: bool) {
        if !self.require("share publicly", Permissions::can_public_link) {
            return;
        }
        let path = format!("/drives/{}/files/{}", enc(&self.drive_id()), enc(file_id));
        self.send(
            "PATCH",
            &path,
            Some(json!({"public": public})),
            |ctl, res| ctl.after_simple(res, "Sharing updated.", Vec::new()),
        );
    }

    /// Sets the full URL prefix of the server's public file route, such as `https://host/public/drive` (the app mounts
    /// the route there). Public links are `{base}/{driveId}/{fileId}/{name}`. Until it is set,
    /// [`DriveController::public_url`] refuses.
    pub fn set_public_base(&self, base: impl Into<String>) {
        let base = base.into();
        self.update(|s| s.public_base = base);
    }

    /// The public URL of a public file, or `None` (with the error set) when the file is not public, not loaded, or the
    /// public base is not set. Public files need no session, so the URL is plain.
    pub fn public_url(&self, file_id: &str) -> Option<String> {
        if !self.require("view files", Permissions::can_view) {
            return None;
        }
        let found = self.read(|s| {
            s.files.iter().find(|f| f.id == file_id).map(|f| {
                (
                    s.public_base.clone(),
                    s.drive_id.clone(),
                    f.id.clone(),
                    f.name.clone(),
                    f.public,
                )
            })
        });
        match found {
            Some((base, drive, id, name, true)) if !base.is_empty() => Some(format!(
                "{}/{}/{}/{}",
                base.trim_end_matches('/'),
                enc(&drive),
                enc(&id),
                enc(&name)
            )),
            Some((_, _, _, _, true)) => {
                self.fail("Public links are not set up for this app.");
                None
            }
            _ => {
                self.fail("That file isn't public.");
                None
            }
        }
    }

    /// Downloads file `file_id` to `dest` (the path the person chose). Streams through the transport; the download shows
    /// in the app's [`DownloadQueue`] until it ends. `reply` runs once with the outcome, on whichever thread answers. A
    /// failure also sets the page's error, and a success sets the notice. Needs `drive.download`, checked first.
    pub fn download(
        &self,
        file_id: &str,
        dest: PathBuf,
        reply: impl FnOnce(Result<(), DriveError>) + Send + 'static,
    ) {
        if !self.require("download files", Permissions::can_download) {
            reply(Err(download_forbidden()));
            return;
        }
        self.fetch_file(file_id, dest, reply);
    }

    /// Makes file `id` ready to open with the OS's default program. The file is downloaded to
    /// `cache_root/drive-open/<fileId>/<name>`, unless a copy of the same size is already there. `reply` gets that path
    /// once the file is ready, and the caller opens it (this crate has no OS dependency), or the error. Needs
    /// `drive.download`, checked first.
    pub fn open(
        &self,
        file_id: &str,
        cache_root: PathBuf,
        reply: impl FnOnce(Result<PathBuf, DriveError>) + Send + 'static,
    ) {
        if !self.require("download files", Permissions::can_download) {
            reply(Err(download_forbidden()));
            return;
        }
        let Some((name, size)) = self.file_info(file_id) else {
            let error = not_listed();
            self.fail(error.message.clone());
            reply(Err(error));
            return;
        };
        let dest = cache_root
            .join("drive-open")
            .join(safe_name(file_id))
            .join(safe_name(&name));
        if fs::metadata(&dest).is_ok_and(|meta| meta.is_file() && meta.len() == size) {
            reply(Ok(dest));
            return;
        }
        let ready = dest.clone();
        self.fetch_file(file_id, dest, move |result| {
            reply(result.map(|()| ready));
        });
    }

    /// Downloads `items` into `dir`, the folder the person chose. A file goes into `dir`. A folder becomes a folder of the
    /// same name in `dir`, and its tree is recreated by listing it recursively. Every file is its own transfer. A name
    /// already in `dir` gets a number before its extension, so nothing is overwritten. The outcome (how many files, or the
    /// first failure) is the page's notice or error, once everything has ended.
    pub fn download_items(&self, items: Vec<ItemRef>, dir: PathBuf) {
        if !self.require("download files", Permissions::can_download) {
            return;
        }
        let walk = Arc::new(Mutex::new(Walk::default()));
        // The walk holds one count of its own until every item is queued, so it cannot finish early.
        lock_walk(&walk).pending = 1;
        let named: Vec<(ItemRef, String)> = self.read(|s| {
            items
                .iter()
                .map(|item| (item.clone(), name_of(s, item)))
                .collect()
        });
        for (item, name) in named {
            match item {
                ItemRef::File(id) => {
                    self.walk_file(&walk, &id, unique_path(&dir, &safe_name(&name)));
                }
                ItemRef::Folder(id) => {
                    self.walk_folder(&walk, Some(id), dir.join(safe_name(&name)));
                }
            }
        }
        self.walk_end(&walk, None);
    }

    /// Streams file `file_id` to `dest` through the download queue. Sets the notice on success and the error on failure.
    fn fetch_file(
        &self,
        file_id: &str,
        dest: PathBuf,
        reply: impl FnOnce(Result<(), DriveError>) + Send + 'static,
    ) {
        let Some((name, size)) = self.file_info(file_id) else {
            let error = not_listed();
            self.fail(error.message.clone());
            reply(Err(error));
            return;
        };
        let path = format!(
            "/drives/{}/files/{}/content",
            enc(&self.drive_id()),
            enc(file_id)
        );
        let ctl = self.clone();
        let label = name.clone();
        self.downloads
            .start(&label, &path, dest, size, move |result| {
                match &result {
                    Ok(()) => ctl.update(|s| s.notice = format!("Saved {name}.")),
                    Err(error) => ctl.fail(error.message.clone()),
                }
                reply(result);
            });
    }

    /// The name and size of file `file_id` in the loaded listing.
    fn file_info(&self, file_id: &str) -> Option<(String, u64)> {
        self.read(|s| {
            s.files
                .iter()
                .find(|f| f.id == file_id)
                .map(|f| (f.name.clone(), f.size))
        })
    }

    /// Counts one more request (a listing or a file) as running in `walk`.
    fn walk_begin(walk: &Arc<Mutex<Walk>>) {
        lock_walk(walk).pending += 1;
    }

    /// Ends one request of `walk`, recording its failure. The last one to end sets the page's notice or error.
    fn walk_end(&self, walk: &Arc<Mutex<Walk>>, failure: Option<String>) {
        let finished = {
            let mut w = lock_walk(walk);
            if let Some(message) = failure {
                w.failures.push(message);
            }
            w.pending -= 1;
            (w.pending == 0).then(|| (w.files, w.failures.clone()))
        };
        if let Some((files, failures)) = finished {
            self.update(|s| match failures.first() {
                None => s.notice = format!("Downloaded {files} file(s)."),
                Some(first) => {
                    s.error = format!("{} download(s) failed: {first}", failures.len());
                }
            });
        }
    }

    fn walk_file(&self, walk: &Arc<Mutex<Walk>>, file_id: &str, dest: PathBuf) {
        Self::walk_begin(walk);
        lock_walk(walk).files += 1;
        let ctl = self.clone();
        let walk = walk.clone();
        self.fetch_file(file_id, dest, move |result| {
            ctl.walk_end(&walk, result.err().map(|error| error.message));
        });
    }

    /// Lists `folder` (`None` is the root), creates `dir`, then queues its folders and files in turn.
    fn walk_folder(&self, walk: &Arc<Mutex<Walk>>, folder: Option<String>, dir: PathBuf) {
        Self::walk_begin(walk);
        let path = list_path(&self.drive_id(), folder.as_deref(), false);
        let ctl = self.clone();
        let walk = walk.clone();
        self.send("GET", &path, None, move |_, res| {
            let failure = match res.and_then(parse::<ListResponse>) {
                Err(error) => Some(error.message),
                Ok(list) => match fs::create_dir_all(&dir) {
                    Err(error) => Some(format!("{}: {error}", dir.display())),
                    Ok(()) => {
                        for folder in &list.folders {
                            ctl.walk_folder(
                                &walk,
                                Some(folder.id.clone()),
                                dir.join(safe_name(&folder.name)),
                            );
                        }
                        for file in &list.files {
                            ctl.walk_file(
                                &walk,
                                &file.id,
                                unique_path(&dir, &safe_name(&file.name)),
                            );
                        }
                        None
                    }
                },
            };
            ctl.walk_end(&walk, failure);
        });
    }

    /// The URL of file `file_id`'s thumbnail, or `None` when the file is known to have none.
    pub fn thumb_url(&self, file_id: &str) -> Option<String> {
        if !self.require("view files", Permissions::can_view) {
            return None;
        }
        let (drive, has_thumb) = self.read(|s| {
            (
                s.drive_id.clone(),
                s.files
                    .iter()
                    .find(|f| f.id == file_id)
                    .map(|f| f.has_thumb),
            )
        });
        if has_thumb == Some(false) {
            return None;
        }
        let path = format!("/drives/{}/files/{}/thumb", enc(&drive), enc(file_id));
        Some(self.transport.content_url(&path))
    }

    /// Whether file `file_id` can get a thumbnail made here: an image with none on the server, at most
    /// [`THUMB_BACKFILL_MAX_BYTES`], the caller may upload, and fewer than [`THUMB_BACKFILL_TRIES`] attempts so far.
    pub fn thumb_backfill_wanted(&self, file_id: &str) -> bool {
        if cfg!(target_arch = "wasm32") {
            return false;
        }
        let wanted = self.read(|s| {
            s.permissions.can("drive.upload")
                && s.files.iter().any(|f| {
                    f.id == file_id
                        && !f.has_thumb
                        && f.mime.starts_with("image/")
                        && f.size <= THUMB_BACKFILL_MAX_BYTES
                })
        });
        let tries = self
            .thumb_tries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(file_id)
            .copied()
            .unwrap_or(0);
        wanted && tries < THUMB_BACKFILL_TRIES
    }

    /// Makes the thumbnail of image `file_id` from its original (downloaded to a temporary file), the same way an upload
    /// does, stores it on the server and marks the file as having one. Blocks until done: call it off the UI thread.
    /// Each call counts as an attempt, and [`DriveController::thumb_backfill_wanted`] refuses after
    /// [`THUMB_BACKFILL_TRIES`]. The error is also logged.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn backfill_thumb(&self, file_id: &str) -> Result<(), String> {
        // One backfill at a time: each downloads an original, which can be large. Callers wait here on their own threads;
        // the listing and thumbnail requests do not take this gate.
        let _turn = BACKFILL_GATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.thumb_backfill_wanted(file_id) {
            return Err("The file does not need a thumbnail here.".to_owned());
        }
        *self
            .thumb_tries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(file_id.to_owned())
            .or_insert(0) += 1;
        let result = self.make_and_store_thumb(file_id);
        if let Err(message) = &result {
            eprintln!("drive: no thumbnail for file {file_id}: {message}");
        }
        result
    }

    /// The web has no thumbnails to make.
    #[cfg(target_arch = "wasm32")]
    pub fn backfill_thumb(&self, _file_id: &str) -> Result<(), String> {
        Err("Thumbnails are made in the desktop app.".to_owned())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn make_and_store_thumb(&self, file_id: &str) -> Result<(), String> {
        let (drive, name) = self.read(|s| {
            let name = s
                .files
                .iter()
                .find(|f| f.id == file_id)
                .map(|f| f.name.clone())
                .unwrap_or_default();
            (s.drive_id.clone(), name)
        });
        let ext = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("bin")
            .to_ascii_lowercase();
        let safe_id: String = file_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let dir = std::env::temp_dir().join("rimelight-thumbs");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let original = dir.join(format!("{safe_id}.{ext}"));

        let content = format!("/drives/{}/files/{}/content", enc(&drive), enc(file_id));
        let (tx, rx) = std::sync::mpsc::channel();
        self.transport.download(
            &content,
            original.clone(),
            Box::new(|_: u64, _: u64| {}),
            Box::new(move |reply: Result<(), DriveError>| {
                let _ = tx.send(reply);
            }),
        );
        let downloaded = rx
            .recv()
            .unwrap_or_else(|_| Err(DriveError::new(None, None, "The download stopped.")));
        let thumb = downloaded.map_err(|e| e.message).and_then(|()| {
            upload::thumb_of_image(&original)
                .ok_or_else(|| "No thumbnail could be made of the file.".to_owned())
        });
        let _ = fs::remove_file(&original);
        let thumb = thumb?;

        let (tx, rx) = std::sync::mpsc::channel();
        self.transport.put_bytes(
            &format!("/drives/{}/files/{}/thumb", enc(&drive), enc(file_id)),
            thumb,
            Box::new(move |reply: Result<Value, DriveError>| {
                let _ = tx.send(reply);
            }),
        );
        rx.recv()
            .unwrap_or_else(|_| Err(DriveError::new(None, None, "The upload stopped.")))
            .map_err(|e| e.message)?;

        self.update(|s| {
            if let Some(file) = s.files.iter_mut().find(|f| f.id == file_id) {
                file.has_thumb = true;
            }
        });
        Ok(())
    }

    /// Loads the references to file `file_id` into the view.
    pub fn refs(&self, file_id: &str) {
        if !self.require("view references", Permissions::can_view) {
            return;
        }
        let (generation, drive) = self.update(|s| {
            s.refs_gen += 1;
            s.refs.clear();
            s.refs_for = Some(file_id.to_owned());
            (s.refs_gen, s.drive_id.clone())
        });
        let path = format!("/drives/{}/files/{}/refs", enc(&drive), enc(file_id));
        self.send("GET", &path, None, move |ctl, res| {
            ctl.after_refs(generation, res)
        });
    }

    fn after_refs(&self, generation: u64, res: Result<Value, DriveError>) {
        self.update(|s| {
            if s.refs_gen != generation {
                return;
            }
            match res.and_then(|value| items_of::<DriveRef>(value, "refs")) {
                Ok(refs) => s.refs = refs,
                Err(e) => s.error = e.message,
            }
        });
    }

    // --- Transfer between drives ------------------------------------------------------------------------------------

    /// Opens the copy or move dialog on the selection, with the other drives as targets.
    pub fn open_transfer(&self, mode: TransferMode) {
        if !self.require("copy items to another drive", Permissions::can_copy_out) {
            return;
        }
        if mode == TransferMode::Move && !self.require("move items", Permissions::can_move) {
            return;
        }
        let items = self.selected_items();
        if items.is_empty() {
            self.fail("Select something to copy or move first.");
            return;
        }
        let current = self.drive_id();
        self.update(|s| {
            s.pending = Some(Pending::Transfer {
                mode,
                items,
                targets: Vec::new(),
                loading: true,
            });
            s.error.clear();
        });
        self.send("GET", "/drives", None, move |ctl, res| {
            ctl.after_targets(current, res)
        });
    }

    fn after_targets(&self, current: String, res: Result<Value, DriveError>) {
        match res.and_then(|value| items_of::<DriveSummary>(value, "drives")) {
            Ok(drives) => self.update(|s| {
                if let Some(Pending::Transfer {
                    targets, loading, ..
                }) = &mut s.pending
                {
                    *targets = drives.into_iter().filter(|d| d.id != current).collect();
                    *loading = false;
                }
            }),
            Err(e) => self.update(|s| {
                s.pending = None;
                s.error = e.message;
            }),
        }
    }

    /// Copies or moves the dialog's items to drive `to`, into its root.
    pub fn transfer(&self, to: &str, mode: TransferMode) {
        if !self.require("copy items to another drive", Permissions::can_copy_out) {
            return;
        }
        if mode == TransferMode::Move && !self.require("move items", Permissions::can_move) {
            return;
        }
        let Some(items) = self.read(|s| match &s.pending {
            Some(Pending::Transfer { items, .. }) if !items.is_empty() => Some(items.clone()),
            _ => None,
        }) else {
            self.fail("Choose items to copy or move first.");
            return;
        };
        let (files, folders) = split_ids(&items);
        let body = json!({
            "to": to,
            "mode": mode.as_str(),
            "files": files,
            "folders": folders,
        });
        let path = format!("/drives/{}/transfer", enc(&self.drive_id()));
        self.send("POST", &path, Some(body), move |ctl, res| {
            ctl.after_transfer(mode, res)
        });
    }

    fn after_transfer(&self, mode: TransferMode, res: Result<Value, DriveError>) {
        match res {
            Ok(_) => {
                let notice = match mode {
                    TransferMode::Copy => "Copied to the other drive.",
                    TransferMode::Move => "Moved to the other drive.",
                };
                self.update(|s| {
                    s.pending = None;
                    s.selection.clear();
                    s.anchor = None;
                    s.error.clear();
                    s.notice = notice.to_owned();
                });
                self.load();
            }
            Err(e) if e.is_name_taken() => self.update(|s| {
                s.error = "A file with that name is already in the other drive. Rename it first."
                    .to_owned();
            }),
            Err(e) => self.update(|s| s.error = e.message),
        }
    }

    // --- Public URL helpers for the glue ----------------------------------------------------------------------------

    /// The items the page would act on now: the dialog's items when one is open, otherwise the selection.
    pub fn target_items(&self) -> Vec<ItemRef> {
        self.read(|s| match &s.pending {
            Some(Pending::MoveTo { items, .. })
            | Some(Pending::Transfer { items, .. })
            | Some(Pending::ConfirmPurge { items })
            | Some(Pending::ConfirmTrashReferenced { items, .. }) => items.clone(),
            _ => s.selection.iter().cloned().collect(),
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------------------------------

/// Percent-encodes one URL path segment or query value.
/// The answer when the caller may not download.
fn download_forbidden() -> DriveError {
    DriveError::new(
        Some(403),
        Some("forbidden"),
        "You don't have permission to download files.",
    )
}

/// The answer for a file the loaded listing does not hold (search hits are not listed; open the folder first).
fn not_listed() -> DriveError {
    DriveError::new(
        None,
        None,
        "That file isn't in the open folder. Open its folder first.",
    )
}

/// A name that is safe as one path segment on every platform: separators and reserved characters become `_`, and a name
/// that is empty or only dots becomes `untitled`.
fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        "untitled".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// `dir/name`, or `dir/stem (2).ext`, `(3)` and so on, the first one not taken.
fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map_or_else(|| name.to_owned(), |s| s.to_string_lossy().into_owned());
    let ext = path
        .extension()
        .map_or_else(String::new, |e| format!(".{}", e.to_string_lossy()));
    (2u32..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or(first)
}

/// The state of one folder download or upload: the requests still running, the files queued, and the failures so far.
#[derive(Default)]
struct Walk {
    pending: usize,
    files: usize,
    failures: Vec<String>,
}

fn lock_walk(walk: &Arc<Mutex<Walk>>) -> MutexGuard<'_, Walk> {
    walk.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn enc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte))
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `?k=v&...` for the non-empty values, or an empty string.
fn query_string(params: &[(&str, String)]) -> String {
    let parts: Vec<String> = params
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| format!("{k}={}", enc(v)))
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

fn list_path(drive: &str, folder: Option<&str>, trash: bool) -> String {
    let trash_value = if trash { "1" } else { "0" };
    let mut params = vec![("trash", trash_value.to_owned())];
    if let Some(folder) = folder {
        params.push(("folder", folder.to_owned()));
    }
    format!("/drives/{}/list{}", enc(drive), query_string(&params))
}

/// Whether the listing is search results: a query, a type or a tag is set, and the trash is not shown. In the trash
/// the query and type filter the listing on the client instead.
fn searching(s: &State) -> bool {
    !s.trash
        && (!s.query.trim().is_empty()
            || s.type_filter != TypeFilter::All
            || s.tag_filter.is_some())
}

fn listing_path(s: &State) -> String {
    if searching(s) {
        let mut params = vec![("q", s.query.trim().to_owned())];
        if let Some(t) = s.type_filter.param() {
            params.push(("type", t.to_owned()));
        }
        if let Some(tag) = &s.tag_filter {
            params.push(("tag", tag.clone()));
        }
        format!(
            "/drives/{}/search{}",
            enc(&s.drive_id),
            query_string(&params)
        )
    } else {
        list_path(&s.drive_id, s.folder.as_deref(), s.trash)
    }
}

/// `/drives/:id/folders/:fid` or `/drives/:id/files/:fid`.
fn item_path(drive: &str, item: &ItemRef) -> String {
    match item {
        ItemRef::Folder(id) => format!("/drives/{}/folders/{}", enc(drive), enc(id)),
        ItemRef::File(id) => format!("/drives/{}/files/{}", enc(drive), enc(id)),
    }
}

/// The path and body of one move. A file moves by `folder`, a folder by `parent`. `name` renames in the same request.
fn move_request(
    drive: &str,
    item: &ItemRef,
    to: Option<&str>,
    name: Option<&str>,
) -> (String, Value) {
    let to_value = to.map_or(Value::Null, |t| json!(t));
    let mut body = match item {
        ItemRef::File(_) => json!({ "folder": to_value }),
        ItemRef::Folder(_) => json!({ "parent": to_value }),
    };
    if let Some(name) = name {
        body["name"] = json!(name);
    }
    (item_path(drive, item), body)
}

fn split_ids(items: &[ItemRef]) -> (Vec<String>, Vec<String>) {
    let mut files = Vec::new();
    let mut folders = Vec::new();
    for item in items {
        match item {
            ItemRef::File(id) => files.push(id.clone()),
            ItemRef::Folder(id) => folders.push(id.clone()),
        }
    }
    (files, folders)
}

fn name_of(s: &State, item: &ItemRef) -> String {
    match item {
        ItemRef::Folder(id) => s
            .folders
            .iter()
            .find(|f| f.id == *id)
            .map(|f| f.name.clone())
            .unwrap_or_default(),
        ItemRef::File(id) => s
            .files
            .iter()
            .find(|f| f.id == *id)
            .map(|f| f.name.clone())
            .unwrap_or_default(),
    }
}

/// One folder listing: the folders, the files and the breadcrumb trail.
type Listing = (Vec<DriveFolder>, Vec<DriveFile>, Vec<CrumbRow>);

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, DriveError> {
    serde_json::from_value(value)
        .map_err(|e| DriveError::new(None, None, format!("Unexpected reply from the server: {e}")))
}

/// Reads a list that is either a bare array or an object holding it under `key`.
fn items_of<T: DeserializeOwned>(value: Value, key: &str) -> Result<Vec<T>, DriveError> {
    let list = if value.is_array() {
        value
    } else {
        value.get(key).cloned().unwrap_or_else(|| json!([]))
    };
    parse(list)
}

fn apply_detail(s: &mut State, value: &Value) {
    if let Some(title) = value["drive"]["title"].as_str() {
        s.title = title.to_owned();
    }
    s.usage = value["usage"].as_u64().unwrap_or(0);
    s.limit = value["limit"].as_u64().unwrap_or(0);
    s.max_file_bytes = value["limits"]["maxFileBytes"].as_u64().unwrap_or(0);
    s.part_bytes = value["limits"]["partBytes"].as_u64().unwrap_or(0);
    s.trash_retention_days = value["limits"]["trashRetentionDays"].as_u64().unwrap_or(0);
    let granted: Vec<String> = value["permissions"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|p| p.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    s.permissions = Permissions::new(granted);
}

fn oriented(ord: Ordering, descending: bool) -> Ordering {
    if descending { ord.reverse() } else { ord }
}

/// The folders and files the page shows, sorted, with the trash filters applied.
fn ordered(s: &State) -> (Vec<&DriveFolder>, Vec<&DriveFile>) {
    let needle = if s.trash {
        s.query.trim().to_lowercase()
    } else {
        String::new()
    };
    let name_ok = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);

    // Folders have no type, so a type filter in the trash hides them.
    let mut folders: Vec<&DriveFolder> = s
        .folders
        .iter()
        .filter(|f| !s.trash || (s.type_filter == TypeFilter::All && name_ok(f.name.as_str())))
        .collect();
    let mut files: Vec<&DriveFile> = s
        .files
        .iter()
        .filter(|f| !s.trash || (s.type_filter.matches(&f.mime) && name_ok(f.name.as_str())))
        .collect();

    let descending = s.sort_desc;
    folders.sort_by(|a, b| {
        let ord = match s.sort {
            SortKey::Date => a.created_at.total_cmp(&b.created_at),
            SortKey::Name | SortKey::Size => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        };
        oriented(ord, descending).then_with(|| a.id.cmp(&b.id))
    });
    files.sort_by(|a, b| {
        let ord = match s.sort {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Date => a.updated_at.total_cmp(&b.updated_at),
        };
        oriented(ord, descending).then_with(|| a.id.cmp(&b.id))
    });
    (folders, files)
}

/// Every visible item in display order: folders, then files.
fn visible_order(s: &State) -> Vec<ItemRef> {
    let (folders, files) = ordered(s);
    folders
        .iter()
        .map(|f| ItemRef::Folder(f.id.clone()))
        .chain(files.iter().map(|f| ItemRef::File(f.id.clone())))
        .collect()
}

/// The expanded folders whose children the tree has not listed yet.
fn tree_missing(s: &State) -> Vec<Option<String>> {
    s.tree_expanded
        .iter()
        .filter(|id| !s.tree_children.contains_key(&Some(id.to_string())))
        .map(|id| Some(id.clone()))
        .collect()
}

/// The tree parents a change to `items` touches: the parent of each folder among them, from its record in the listing
/// (a folder the listing does not show counts as the root). Files are not in the tree.
fn tree_parents(s: &State, items: &[ItemRef]) -> Vec<Option<String>> {
    items
        .iter()
        .filter_map(|item| match item {
            ItemRef::Folder(id) => Some(
                s.folders
                    .iter()
                    .find(|folder| &folder.id == id)
                    .and_then(|folder| folder.parent_id.clone()),
            ),
            ItemRef::File(_) => None,
        })
        .collect()
}

/// The tree parents a move of `items` into `to` touches: the source parents of the moved folders, and `to` when there are
/// any.
fn move_parents(s: &State, items: &[ItemRef], to: &Option<String>) -> Vec<Option<String>> {
    let mut parents = tree_parents(s, items);
    if !parents.is_empty() {
        parents.push(to.clone());
    }
    parents
}

/// The folder tree: the drive root, with the listed folders under it and, under each expanded one, its own.
fn tree_root(s: &State) -> FolderTreeNode {
    FolderTreeNode {
        folder: None,
        name: s.title.clone(),
        expanded: true,
        has_children: false,
        selected: s.folder.is_none(),
        children: tree_children(s, None),
    }
}

/// The folders listed under `parent` (`None` is the drive root). Only an expanded folder has children in the tree.
fn tree_children(s: &State, parent: Option<&str>) -> Vec<FolderTreeNode> {
    let Some(children) = s.tree_children.get(&parent.map(str::to_owned)) else {
        return Vec::new();
    };
    children
        .iter()
        .map(|folder| {
            let expanded = s.tree_expanded.contains(&folder.id);
            // Once the folder's children are listed, the listing is the truth; before that, the server's count decides.
            let has_children = match s.tree_children.get(&Some(folder.id.clone())) {
                Some(listed) => !listed.is_empty(),
                None => folder.child_folder_count > 0,
            };
            FolderTreeNode {
                folder: Some(folder.id.clone()),
                name: folder.name.clone(),
                expanded,
                has_children,
                selected: s.folder.as_deref() == Some(folder.id.as_str()),
                children: if expanded {
                    tree_children(s, Some(folder.id.as_str()))
                } else {
                    Vec::new()
                },
            }
        })
        .collect()
}

/// The rows of a nested folder tree, top to bottom, for the Tree: a row's depth is its distance from the root, and a
/// node's children follow it. Only the nodes present in `root` are rows, so a collapsed folder shows no children.
pub fn flatten_folder_tree(root: &FolderTreeNode) -> Vec<FolderTreeRow> {
    fn push(node: &FolderTreeNode, depth: usize, rows: &mut Vec<FolderTreeRow>) {
        rows.push(FolderTreeRow {
            folder: node.folder.clone(),
            name: node.name.clone(),
            depth,
            expanded: node.expanded,
            has_children: node.has_children,
            selected: node.selected,
        });
        for child in &node.children {
            push(child, depth + 1, rows);
        }
    }
    let mut rows = Vec::new();
    push(root, 0, &mut rows);
    rows
}

fn build_view(s: &State) -> DriveView {
    let (folders, files) = ordered(s);
    let folder_rows: Vec<FolderRow> = folders
        .into_iter()
        .map(|f| FolderRow {
            selected: s.selection.contains(&ItemRef::Folder(f.id.clone())),
            folder: f.clone(),
        })
        .collect();
    let file_rows: Vec<FileRow> = files
        .into_iter()
        .map(|f| FileRow {
            selected: s.selection.contains(&ItemRef::File(f.id.clone())),
            tags: f.tags.clone(),
            file: f.clone(),
        })
        .collect();
    let inspector_tags = match &s.inspector {
        Some(ItemRef::File(id)) => s
            .files
            .iter()
            .find(|f| &f.id == id)
            .map(|f| f.tags.clone())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    DriveView {
        drive_id: s.drive_id.clone(),
        title: s.title.clone(),
        folder: s.folder.clone(),
        path: s.path.clone(),
        folders: folder_rows,
        files: file_rows,
        selection: s.selection.iter().cloned().collect(),
        searching: searching(s),
        query: s.query.clone(),
        type_filter: s.type_filter,
        tag_filter: s.tag_filter.clone(),
        available_tags: s.available_tags.clone(),
        trash: s.trash,
        sort: s.sort,
        sort_desc: s.sort_desc,
        view_mode: s.view_mode,
        usage: s.usage,
        limit: s.limit,
        max_file_bytes: s.max_file_bytes,
        part_bytes: s.part_bytes,
        trash_retention_days: s.trash_retention_days,
        permissions: s.permissions.clone(),
        loading: s.loading,
        error: s.error.clone(),
        notice: s.notice.clone(),
        pending: s.pending.clone(),
        inspector: s.inspector.clone(),
        inspector_tags,
        refs: s.refs.clone(),
        refs_for: s.refs_for.clone(),
        tree: tree_root(s),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------------------------------
// Search across drives (the app-wide search provider)
// ---------------------------------------------------------------------------------------------------------------------

/// The shortest query the drive search runs for. Shorter text runs nothing.
pub const SEARCH_MIN_CHARS: usize = 2;

/// One hit of the app-wide drive search: a file or a folder in one drive.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub drive_id: String,
    pub drive_title: String,
    pub item: ItemRef,
    pub name: String,
    /// The item's full path, its own name included, such as `"Projects/Art/cat.png"`.
    pub path: String,
    /// The folder that holds the item, or `None` when it sits at the drive root.
    pub folder: Option<String>,
    /// The file's mime type. `None` for a folder.
    pub mime: Option<String>,
}

impl SearchHit {
    /// The line under the name: the drive's title, then the item's path.
    pub fn location(&self) -> String {
        format!("{} · {}", self.drive_title, self.path)
    }

    /// The name of the kind icon in the shared icon set: a folder, an image, a video, music, or a document for any other
    /// file.
    pub fn icon(&self) -> &'static str {
        match self.mime.as_deref() {
            None => "folder",
            Some(mime) => match TypeFilter::of_mime(mime) {
                TypeFilter::Images => "image",
                TypeFilter::Videos => "video",
                TypeFilter::Audio => "music",
                _ => "file-text",
            },
        }
    }
}

/// Merges the drive search replies into one list of at most `cap` hits, best match first.
///
/// `replies` pairs each drive the caller can view with its `search` reply. A hit ranks by its name against `query` (case
/// ignored): an exact name first, then a name that starts with the query, then a name that contains it, then a hit the
/// server found by its path, tags or type alone. Within a rank hits sort by name, then drive title, then path. The same
/// item in the same drive is listed once.
pub fn search_all(
    query: &str,
    replies: &[(DriveSummary, SearchResponse)],
    cap: usize,
) -> Vec<SearchHit> {
    let needle = query.trim().to_lowercase();
    let mut ranked: Vec<(u8, SearchHit)> = Vec::new();
    for (drive, reply) in replies {
        for folder in &reply.folders {
            ranked.push((
                rank_name(&needle, &folder.name),
                SearchHit {
                    drive_id: drive.id.clone(),
                    drive_title: drive.title.clone(),
                    item: ItemRef::Folder(folder.id.clone()),
                    name: folder.name.clone(),
                    path: folder.path.clone().unwrap_or_else(|| folder.name.clone()),
                    folder: folder.parent_id.clone(),
                    mime: None,
                },
            ));
        }
        for file in &reply.files {
            ranked.push((
                rank_name(&needle, &file.name),
                SearchHit {
                    drive_id: drive.id.clone(),
                    drive_title: drive.title.clone(),
                    item: ItemRef::File(file.id.clone()),
                    name: file.name.clone(),
                    path: file.path.clone().unwrap_or_else(|| file.name.clone()),
                    folder: file.folder_id.clone(),
                    mime: Some(file.mime.clone()),
                },
            ));
        }
    }
    ranked.sort_by(|(rank_a, a), (rank_b, b)| {
        rank_a
            .cmp(rank_b)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.drive_title.cmp(&b.drive_title))
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut seen: BTreeSet<(String, ItemRef)> = BTreeSet::new();
    ranked
        .into_iter()
        .map(|(_, hit)| hit)
        .filter(|hit| seen.insert((hit.drive_id.clone(), hit.item.clone())))
        .take(cap)
        .collect()
}

/// 0 for an exact name, 1 for a name that starts with `needle`, 2 for one that contains it, 3 for any other hit.
fn rank_name(needle: &str, name: &str) -> u8 {
    let name = name.to_lowercase();
    if name == needle {
        0
    } else if name.starts_with(needle) {
        1
    } else if name.contains(needle) {
        2
    } else {
        3
    }
}

type SearchDone = Box<dyn FnOnce(Vec<SearchHit>) + Send>;

#[derive(Default)]
struct SearchState {
    /// The drives the caller can view, read once per session. `None` until the first search reads them.
    drives: Option<Vec<DriveSummary>>,
    /// Bumped by each search. A search that a newer one has overtaken does not run its callback.
    generation: u64,
}

/// The replies of one search, collected until the last drive answers.
struct Gather {
    remaining: usize,
    replies: Vec<(DriveSummary, SearchResponse)>,
    done: Option<SearchDone>,
}

/// The app-wide search of the drives: asks every drive the caller can view, merges the replies and runs one callback.
///
/// The drive list is read once and kept (see [`DriveSearch::forget_drives`]). A search whose reply arrives after a newer
/// search started does not run its callback. Clone it freely: every clone shares the same state.
#[derive(Clone)]
pub struct DriveSearch {
    transport: Arc<dyn DriveTransport>,
    state: Arc<Mutex<SearchState>>,
}

impl DriveSearch {
    pub fn new(transport: Arc<dyn DriveTransport>) -> Self {
        Self {
            transport,
            state: Arc::new(Mutex::new(SearchState::default())),
        }
    }

    /// Searches every drive the caller can view for `query`, and runs `done` once with at most `cap` merged hits. Text
    /// shorter than [`SEARCH_MIN_CHARS`] (trimmed) sends nothing and runs `done` with no hits. `done` may run on any thread,
    /// including inside this call.
    pub fn search(
        &self,
        query: &str,
        cap: usize,
        done: impl FnOnce(Vec<SearchHit>) + Send + 'static,
    ) {
        let query = query.trim().to_owned();
        let generation = {
            let mut state = self.lock();
            state.generation += 1;
            state.generation
        };
        let done: SearchDone = Box::new(done);
        if query.chars().count() < SEARCH_MIN_CHARS {
            done(Vec::new());
            return;
        }
        let cached = self.lock().drives.clone();
        match cached {
            Some(drives) => self.fan_out(generation, query, cap, drives, done),
            None => {
                let this = self.clone();
                self.transport.request(
                    "GET",
                    "/drives",
                    None,
                    Box::new(move |res: Result<Value, DriveError>| match res {
                        Ok(value) => {
                            let drives =
                                items_of::<DriveSummary>(value, "drives").unwrap_or_default();
                            this.lock().drives = Some(drives.clone());
                            this.fan_out(generation, query, cap, drives, done);
                        }
                        // Nothing is cached on failure, so the next search asks again.
                        Err(_) => this.finish(generation, done, Vec::new()),
                    }),
                );
            }
        }
    }

    /// Drops the cached drive list, so the next search reads it again (after a change of drives, for example).
    pub fn forget_drives(&self) {
        self.lock().drives = None;
    }

    fn lock(&self) -> MutexGuard<'_, SearchState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sends one search request per drive and runs `done` after the last reply.
    fn fan_out(
        &self,
        generation: u64,
        query: String,
        cap: usize,
        drives: Vec<DriveSummary>,
        done: SearchDone,
    ) {
        if drives.is_empty() {
            self.finish(generation, done, Vec::new());
            return;
        }
        let encoded = enc(&query);
        let gather = Arc::new(Mutex::new(Gather {
            remaining: drives.len(),
            replies: Vec::new(),
            done: Some(done),
        }));
        for drive in drives {
            let path = format!("/drives/{}/search?q={encoded}", enc(&drive.id));
            let this = self.clone();
            let gather = Arc::clone(&gather);
            let query = query.clone();
            self.transport.request(
                "GET",
                &path,
                None,
                Box::new(move |res: Result<Value, DriveError>| {
                    let finished = {
                        let mut g = gather
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        // A drive whose search failed contributes nothing; the others still show.
                        if let Ok(reply) = res.and_then(parse::<SearchResponse>) {
                            g.replies.push((drive, reply));
                        }
                        g.remaining -= 1;
                        if g.remaining == 0 {
                            let done = g.done.take();
                            let replies = std::mem::take(&mut g.replies);
                            done.map(|done| (done, replies))
                        } else {
                            None
                        }
                    };
                    if let Some((done, replies)) = finished {
                        this.finish(generation, done, search_all(&query, &replies, cap));
                    }
                }),
            );
        }
    }

    /// Runs `done` with `hits`, unless a newer search has started since `generation`.
    fn finish(&self, generation: u64, done: SearchDone, hits: Vec<SearchHit>) {
        let current = self.lock().generation == generation;
        if current {
            done(hits);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Thumbnail fetches
// ---------------------------------------------------------------------------------------------------------------------

/// Thumbnail fetches in flight at once. More would flood the connection pool and delay folder listings.
pub const THUMB_FETCHES: usize = 4;

/// The app's authenticated GET of an absolute URL: the bytes, or the failure. Each app passes its own transport's.
pub type ThumbFetch =
    Arc<dyn Fn(String, Box<dyn FnOnce(Result<Vec<u8>, DriveError>) + Send>) + Send + Sync>;

/// A thumbnail to fetch. `generation` is the listing it was asked for, and `done` gets the bytes (it decodes them and
/// keeps the picture). `done` runs on whichever thread the fetch answers on.
pub struct ThumbJob {
    pub generation: u64,
    pub url: String,
    pub done: Box<dyn FnOnce(Result<Vec<u8>, DriveError>) + Send>,
}

/// Fetches thumbnails at most [`THUMB_FETCHES`] at a time. Waiting jobs of an older generation are dropped when the
/// generation changes, since the listing they were for is gone. Clones share the queue.
#[derive(Clone)]
pub struct ThumbQueue {
    fetch: ThumbFetch,
    state: Arc<Mutex<ThumbQueueState>>,
}

#[derive(Default)]
struct ThumbQueueState {
    generation: u64,
    /// Every job here is of `generation`: `push` and `set_generation` keep it so.
    waiting: VecDeque<ThumbJob>,
    in_flight: usize,
}

impl ThumbQueue {
    /// A queue that fetches through `fetch`.
    pub fn new(fetch: ThumbFetch) -> Self {
        Self {
            fetch,
            state: Arc::new(Mutex::new(ThumbQueueState::default())),
        }
    }

    /// Makes `generation` the current one and drops the waiting jobs of the others. Call it when the listing changes.
    pub fn set_generation(&self, generation: u64) {
        let mut state = self.lock();
        state.generation = generation;
        state.waiting.retain(|job| job.generation == generation);
    }

    /// Queues `jobs` and starts as many as there are free slots. Jobs of an older generation are dropped.
    pub fn push(&self, jobs: Vec<ThumbJob>) {
        {
            let mut state = self.lock();
            let current = state.generation;
            state
                .waiting
                .extend(jobs.into_iter().filter(|job| job.generation == current));
        }
        self.pump();
    }

    fn lock(&self) -> MutexGuard<'_, ThumbQueueState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Starts waiting jobs while a slot is free. The lock is not held across a fetch, since a fetch may answer at once.
    fn pump(&self) {
        loop {
            let job = {
                let mut state = self.lock();
                if state.in_flight >= THUMB_FETCHES {
                    return;
                }
                let Some(job) = state.waiting.pop_front() else {
                    return;
                };
                state.in_flight += 1;
                job
            };
            let queue = self.clone();
            let ThumbJob { url, done, .. } = job;
            (self.fetch)(
                url,
                Box::new(move |result: Result<Vec<u8>, DriveError>| {
                    {
                        let mut state = queue.lock();
                        state.in_flight = state.in_flight.saturating_sub(1);
                    }
                    done(result);
                    queue.pump();
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn tree_node(folder: &str, expanded: bool, children: Vec<FolderTreeNode>) -> FolderTreeNode {
        FolderTreeNode {
            folder: Some(folder.to_owned()),
            name: folder.to_owned(),
            expanded,
            has_children: true,
            selected: false,
            children,
        }
    }

    #[test]
    fn flatten_folder_tree_gives_depth_in_order_and_skips_collapsed_children() {
        let root = FolderTreeNode {
            folder: None,
            name: "Drive".to_owned(),
            expanded: true,
            has_children: false,
            selected: false,
            children: vec![
                tree_node("a", true, vec![tree_node("a1", false, Vec::new())]),
                tree_node("b", false, Vec::new()),
            ],
        };
        let rows = flatten_folder_tree(&root);
        let shape: Vec<(Option<&str>, usize, bool)> = rows
            .iter()
            .map(|row| (row.folder.as_deref(), row.depth, row.expanded))
            .collect();
        assert_eq!(
            shape,
            vec![
                (None, 0, true),
                (Some("a"), 1, true),
                (Some("a1"), 2, false),
                (Some("b"), 1, false),
            ]
        );
    }

    /// A canned answer for one method and path. Each answer is used once, except the last, which repeats.
    struct Rule {
        method: String,
        path: String,
        answers: VecDeque<Result<Value, DriveError>>,
    }

    #[derive(Default)]
    struct Fake {
        rules: Mutex<Vec<Rule>>,
        /// Method, path (with its query), body, for every request.
        log: Mutex<Vec<(String, String, Option<Value>)>>,
    }

    impl Fake {
        fn answer(&self, method: &str, path: &str, answers: Vec<Result<Value, DriveError>>) {
            self.rules.lock().unwrap().push(Rule {
                method: method.to_owned(),
                path: path.to_owned(),
                answers: answers.into(),
            });
        }

        fn ok(&self, method: &str, path: &str, value: Value) {
            self.answer(method, path, vec![Ok(value)]);
        }

        /// The answer for a request. The path is matched without its query. The last matching rule wins.
        fn respond(&self, method: &str, path: &str) -> Result<Value, DriveError> {
            let base = path.split('?').next().unwrap_or(path);
            let mut rules = self.rules.lock().unwrap();
            for rule in rules.iter_mut().rev() {
                if rule.method == method && rule.path == base && !rule.answers.is_empty() {
                    return if rule.answers.len() > 1 {
                        rule.answers.pop_front().unwrap()
                    } else {
                        rule.answers.front().unwrap().clone()
                    };
                }
            }
            Err(DriveError::new(
                Some(404),
                None,
                format!("no rule for {method} {path}"),
            ))
        }

        /// The logged requests with `method`, as (path, body).
        fn requests(&self, method: &str) -> Vec<(String, Option<Value>)> {
            self.log
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, _, _)| m.as_str() == method)
                .map(|(_, p, b)| (p.clone(), b.clone()))
                .collect()
        }
    }

    impl DriveTransport for Fake {
        fn request(
            &self,
            method: &str,
            path: &str,
            body: Option<Value>,
            reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
        ) {
            self.log
                .lock()
                .unwrap()
                .push((method.to_owned(), path.to_owned(), body));
            let answer = self.respond(method, path);
            reply(answer);
        }

        fn put_bytes(
            &self,
            path: &str,
            _bytes: Vec<u8>,
            reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
        ) {
            self.log
                .lock()
                .unwrap()
                .push(("PUT".to_owned(), path.to_owned(), None));
            reply(Ok(json!({})));
        }

        fn content_url(&self, path: &str) -> String {
            format!("https://drive.test{path}")
        }

        /// Writes the ten bytes `0123456789` to `dest` through [`PartFile`], as a real transport does, and logs the path
        /// under the method `DOWNLOAD`.
        fn download(
            &self,
            path: &str,
            dest: PathBuf,
            progress: Box<dyn Fn(u64, u64) + Send>,
            reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
        ) {
            self.log
                .lock()
                .unwrap()
                .push(("DOWNLOAD".to_owned(), path.to_owned(), None));
            let result = (|| -> io::Result<()> {
                let mut file = PartFile::create(&dest)?;
                file.write(b"0123456789")?;
                progress(10, 10);
                file.finish()
            })();
            reply(result.map_err(|e| DriveError::new(None, None, e.to_string())));
        }
    }

    fn controller(fake: &Arc<Fake>) -> DriveController {
        DriveController::new(
            fake.clone(),
            "user:me",
            "My drive",
            Arc::new(|| {}),
            DownloadQueue::new(fake.clone(), Arc::new(|| {})),
        )
    }

    fn folder_json(id: &str, name: &str) -> Value {
        json!({
            "id": id,
            "parentId": null,
            "name": name,
            "createdAt": 1.0,
            "createdBy": "me",
            "trashedAt": null,
            "trashedBy": null
        })
    }

    fn file_json(id: &str, name: &str) -> Value {
        json!({
            "id": id,
            "folderId": null,
            "name": name,
            "mime": "image/png",
            "size": 10,
            "hasThumb": true,
            "width": null,
            "height": null,
            "durationMs": null,
            "public": false,
            "createdAt": 1.0,
            "createdBy": "me",
            "updatedAt": 1.0,
            "trashedAt": null,
            "trashedBy": null,
            "uploadState": "ready"
        })
    }

    /// The detail and root listing of drive `user:me`, with the given permissions. The root listing's `path` is empty:
    /// the server does not list the root.
    fn standard(fake: &Fake, permissions: &[&str]) {
        fake.ok(
            "GET",
            "/drives/user%3Ame",
            json!({
                "drive": {"id": "user:me", "title": "Mine"},
                "usage": 10,
                "limit": 100,
                "limits": {"maxFileBytes": 5000, "partBytes": 1000, "trashRetentionDays": 30},
                "permissions": permissions
            }),
        );
        fake.ok(
            "GET",
            "/drives/user%3Ame/list",
            json!({
                "folders": [folder_json("f1", "Projects")],
                "files": [file_json("a1", "a.txt")],
                "path": []
            }),
        );
    }

    #[test]
    fn open_folder_lists_the_folder_and_sends_it() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view"]);
        let ctl = controller(&fake);
        ctl.load();
        let view = ctl.view();
        assert_eq!(view.title, "Mine");
        assert_eq!(view.usage, 10);
        assert_eq!(view.limit, 100);
        assert_eq!(view.folders.len(), 1);
        assert_eq!(view.files.len(), 1);
        assert!(view.error.is_empty());

        ctl.open_folder(Some("f1".to_owned()));
        assert_eq!(ctl.view().folder.as_deref(), Some("f1"));
        let lists = fake.requests("GET");
        assert!(lists.iter().any(|(p, _)| p.contains("folder=f1")));
    }

    #[test]
    fn name_taken_opens_the_conflict_and_accepting_retries_with_the_suggestion() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view", "drive.rename"]);
        fake.answer(
            "PATCH",
            "/drives/user%3Ame/files/a1",
            vec![
                Err(DriveError::from_body(
                    Some(409),
                    &json!({"error": "name_taken", "suggestion": "a (2).txt"}),
                    "taken",
                )),
                Ok(json!({})),
            ],
        );
        let ctl = controller(&fake);
        ctl.load();
        ctl.rename(ItemRef::File("a1".to_owned()), "a.txt");

        let suggestion = match &ctl.view().pending {
            Some(Pending::RenameConflict { suggestion, .. }) => suggestion.clone(),
            other => panic!("expected a name conflict, got {other:?}"),
        };
        assert_eq!(suggestion.as_deref(), Some("a (2).txt"));

        ctl.accept_conflict();
        let view = ctl.view();
        assert!(
            view.pending.is_none(),
            "the conflict closes after the retry succeeds"
        );
        assert!(view.error.is_empty());
        let patches = fake.requests("PATCH");
        assert_eq!(patches.len(), 2);
        assert_eq!(patches[1].1, Some(json!({"name": "a (2).txt"})));
    }

    #[test]
    fn referenced_trash_opens_confirmation_and_confirming_forces() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view", "drive.trash"]);
        let referenced = DriveError::from_body(
            Some(409),
            &json!({
                "error": "referenced",
                "refs": [{
                    "fileId": "a1",
                    "sourceKind": "page",
                    "sourceId": "p1",
                    "sourceTitle": "Home",
                    "createdAt": 1.0
                }]
            }),
            "referenced",
        );
        fake.answer(
            "POST",
            "/drives/user%3Ame/trash",
            vec![Err(referenced), Ok(json!({}))],
        );
        let ctl = controller(&fake);
        ctl.load();
        ctl.select(ItemRef::File("a1".to_owned()));
        ctl.trash(false);

        match &ctl.view().pending {
            Some(Pending::ConfirmTrashReferenced { refs, action, .. }) => {
                assert_eq!(*action, Destructive::Trash);
                assert_eq!(refs.len(), 1);
                assert_eq!(refs[0].source_title, "Home");
            }
            other => panic!("expected the referenced confirmation, got {other:?}"),
        }

        ctl.confirm_referenced();
        assert!(ctl.view().pending.is_none());
        let posts = fake.requests("POST");
        assert_eq!(posts.len(), 2);
        assert!(posts[1].0.ends_with("/trash?force=1"), "got {}", posts[1].0);
    }

    #[test]
    fn a_viewer_is_refused_before_any_request() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view"]);
        let ctl = controller(&fake);
        ctl.load();
        ctl.select(ItemRef::File("a1".to_owned()));
        ctl.rename(ItemRef::File("a1".to_owned()), "b.txt");
        assert!(ctl.view().error.contains("permission"));
        ctl.trash(false);
        assert!(ctl.view().error.contains("permission"));
        ctl.new_folder("x");
        assert!(ctl.view().error.contains("permission"));
        ctl.purge();
        assert!(ctl.view().error.contains("permission"));

        assert!(fake.requests("PATCH").is_empty());
        assert!(fake.requests("POST").is_empty());
        assert!(fake.requests("DELETE").is_empty());
        assert!(ctl.view().pending.is_none());
    }

    #[test]
    fn the_path_starts_at_the_root_and_the_detail_carries_the_limits() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view"]);
        let ctl = controller(&fake);
        ctl.load();
        let root = ctl.view();
        assert_eq!(root.max_file_bytes, 5000);
        assert_eq!(root.part_bytes, 1000);
        assert_eq!(root.trash_retention_days, 30);
        assert_eq!(
            root.path,
            vec![PathCrumb {
                id: None,
                name: "Mine".to_owned()
            }]
        );

        // The server lists the folder's crumbs without the root.
        fake.ok(
            "GET",
            "/drives/user%3Ame/list",
            json!({
                "folders": [],
                "files": [],
                "path": [{"id": "f1", "name": "Projects"}]
            }),
        );
        ctl.open_folder(Some("f1".to_owned()));
        assert_eq!(
            ctl.view().path,
            vec![
                PathCrumb {
                    id: None,
                    name: "Mine".to_owned()
                },
                PathCrumb {
                    id: Some("f1".to_owned()),
                    name: "Projects".to_owned()
                },
            ]
        );
    }

    #[test]
    fn type_filters_follow_the_server_mime_groups() {
        assert_eq!(TypeFilter::of_mime("application/zip"), TypeFilter::Archives);
        assert_eq!(
            TypeFilter::of_mime("application/pdf; charset=binary"),
            TypeFilter::Documents
        );
        assert_eq!(
            TypeFilter::of_mime(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            ),
            TypeFilter::Documents
        );
        assert_eq!(
            TypeFilter::of_mime("application/vnd.something"),
            TypeFilter::Other
        );
        assert_eq!(
            TypeFilter::of_mime("application/octet-stream"),
            TypeFilter::Other
        );
        assert_eq!(TypeFilter::Archives.param(), Some("archive"));
        assert_eq!(TypeFilter::Documents.param(), Some("document"));
    }

    #[test]
    fn public_links_are_built_on_the_public_base() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view", "drive.download"]);
        let ctl = controller(&fake);
        ctl.load();

        // A public file, and the app's public route.
        let mut public = file_json("a1", "a.txt");
        public["public"] = json!(true);
        fake.ok(
            "GET",
            "/drives/user%3Ame/list",
            json!({"folders": [], "files": [public], "path": []}),
        );
        ctl.load();
        assert_eq!(ctl.public_url("a1"), None, "no public base is set yet");
        ctl.set_public_base("https://host/public/drive/");
        assert_eq!(
            ctl.public_url("a1").as_deref(),
            Some("https://host/public/drive/user%3Ame/a1/a.txt")
        );
    }

    /// A scratch directory unique to one test, emptied first.
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drive_ui-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn download_streams_the_file_and_leaves_no_part_file() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view", "drive.download"]);
        let downloads = DownloadQueue::new(fake.clone(), Arc::new(|| {}));
        let ctl = DriveController::new(
            fake.clone(),
            "user:me",
            "My drive",
            Arc::new(|| {}),
            downloads.clone(),
        );
        ctl.load();
        let dir = scratch("download");
        let dest = dir.join("a.txt");
        let (tx, rx) = std::sync::mpsc::channel();
        ctl.download("a1", dest.clone(), move |res| {
            let _ = tx.send(res);
        });
        assert!(rx.recv().unwrap().is_ok());
        assert_eq!(fs::read(&dest).unwrap(), b"0123456789");
        assert!(!dir.join("a.txt.part").exists());
        assert!(
            downloads.items().is_empty(),
            "a finished download leaves the list"
        );
        assert_eq!(ctl.view().notice, "Saved a.txt.");
        let requests = fake.requests("DOWNLOAD");
        assert_eq!(requests[0].0, "/drives/user%3Ame/files/a1/content");
    }

    #[test]
    fn download_needs_the_download_permission_before_any_request() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view"]);
        let ctl = controller(&fake);
        ctl.load();
        let (tx, rx) = std::sync::mpsc::channel();
        ctl.download("a1", scratch("refused").join("a.txt"), move |res| {
            let _ = tx.send(res);
        });
        let error = rx.recv().unwrap().unwrap_err();
        assert_eq!(error.status, Some(403));
        assert!(fake.requests("DOWNLOAD").is_empty());
    }

    #[test]
    fn open_downloads_once_and_reuses_the_cached_copy_of_the_same_size() {
        let fake = Arc::new(Fake::default());
        standard(&fake, &["drive.view", "drive.download"]);
        let ctl = controller(&fake);
        ctl.load();
        let root = scratch("open");

        let (tx, rx) = std::sync::mpsc::channel();
        ctl.open("a1", root.clone(), move |res| {
            let _ = tx.send(res);
        });
        let path = rx.recv().unwrap().unwrap();
        assert_eq!(path, root.join("drive-open").join("a1").join("a.txt"));
        assert_eq!(fake.requests("DOWNLOAD").len(), 1);

        // The second open finds the file of the same size and does not download it again.
        let (tx, rx) = std::sync::mpsc::channel();
        ctl.open("a1", root.clone(), move |res| {
            let _ = tx.send(res);
        });
        assert_eq!(rx.recv().unwrap().unwrap(), path);
        assert_eq!(fake.requests("DOWNLOAD").len(), 1);
    }

    #[test]
    fn part_file_renames_on_finish_and_is_removed_when_dropped() {
        let dir = scratch("part");
        let dest = dir.join("x.bin");
        let mut file = PartFile::create(&dest).unwrap();
        file.write(b"abc").unwrap();
        assert!(dir.join("x.bin.part").exists());
        file.finish().unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"abc");
        assert!(!dir.join("x.bin.part").exists());

        let abandoned = dir.join("y.bin");
        let mut file = PartFile::create(&abandoned).unwrap();
        file.write(b"partial").unwrap();
        drop(file);
        assert!(!abandoned.exists());
        assert!(!dir.join("y.bin.part").exists());
    }

    #[test]
    fn names_are_made_safe_and_clashes_get_a_number() {
        assert_eq!(safe_name("a/b:c?.txt"), "a_b_c_.txt");
        assert_eq!(safe_name(".."), "untitled");
        assert_eq!(safe_name("  "), "untitled");
        let dir = scratch("clash");
        assert_eq!(unique_path(&dir, "cat.png"), dir.join("cat.png"));
        fs::write(dir.join("cat.png"), b"x").unwrap();
        assert_eq!(unique_path(&dir, "cat.png"), dir.join("cat (2).png"));
    }

    fn summary(id: &str, title: &str) -> DriveSummary {
        DriveSummary {
            id: id.to_owned(),
            title: title.to_owned(),
            usage: 0,
            limit: 0,
            permissions: Vec::new(),
        }
    }

    fn search_reply(folders: Value, files: Value) -> SearchResponse {
        serde_json::from_value(json!({"folders": folders, "files": files})).unwrap()
    }

    fn found_file(id: &str, name: &str, path: &str, mime: &str) -> Value {
        json!({
            "id": id,
            "folderId": "f-parent",
            "name": name,
            "mime": mime,
            "size": 1,
            "hasThumb": false,
            "public": false,
            "createdAt": 1.0,
            "createdBy": "me",
            "updatedAt": 1.0,
            "uploadState": "ready",
            "path": path
        })
    }

    fn found_folder(id: &str, name: &str, path: &str) -> Value {
        json!({
            "id": id,
            "parentId": null,
            "name": name,
            "createdAt": 1.0,
            "createdBy": "me",
            "path": path
        })
    }

    fn names(hits: &[SearchHit]) -> Vec<String> {
        hits.iter().map(|h| h.name.clone()).collect()
    }

    #[test]
    fn search_all_ranks_exact_then_prefix_then_contains() {
        let replies = vec![(
            summary("user:me", "Personal"),
            search_reply(
                json!([found_folder("d1", "my cats", "my cats")]),
                json!([
                    found_file("f1", "cat", "cat", "image/png"),
                    found_file(
                        "f2",
                        "catalogue.pdf",
                        "Docs/catalogue.pdf",
                        "application/pdf"
                    ),
                    found_file("f3", "the cat sat", "the cat sat", "text/plain"),
                ]),
            ),
        )];
        let hits = search_all("Cat", &replies, 20);
        assert_eq!(
            names(&hits),
            vec!["cat", "catalogue.pdf", "my cats", "the cat sat"]
        );
    }

    #[test]
    fn search_all_orders_equal_ranks_by_name_then_drive_title() {
        let replies = vec![
            (
                summary("org:org", "Company"),
                search_reply(
                    json!([]),
                    json!([found_file("f2", "b.txt", "b.txt", "text/plain")]),
                ),
            ),
            (
                summary("user:me", "Personal"),
                search_reply(
                    json!([]),
                    json!([
                        found_file("f1", "a.txt", "a.txt", "text/plain"),
                        found_file("f3", "b.txt", "b.txt", "text/plain"),
                    ]),
                ),
            ),
        ];
        let hits = search_all("txt", &replies, 20);
        let keys: Vec<(String, String)> = hits
            .iter()
            .map(|h| (h.name.clone(), h.drive_title.clone()))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("a.txt".to_owned(), "Personal".to_owned()),
                ("b.txt".to_owned(), "Company".to_owned()),
                ("b.txt".to_owned(), "Personal".to_owned()),
            ]
        );
    }

    #[test]
    fn search_all_caps_the_merged_list_and_keeps_the_best() {
        let replies = vec![(
            summary("user:me", "Personal"),
            search_reply(
                json!([]),
                json!([
                    found_file("f1", "zzz cat", "zzz cat", "image/png"),
                    found_file("f2", "cat", "cat", "image/png"),
                    found_file("f3", "cats", "cats", "image/png"),
                ]),
            ),
        )];
        let hits = search_all("cat", &replies, 2);
        assert_eq!(names(&hits), vec!["cat", "cats"]);
    }

    #[test]
    fn search_all_lists_an_item_once_per_drive() {
        let replies = vec![
            (
                summary("user:me", "Personal"),
                search_reply(
                    json!([]),
                    json!([found_file("f1", "same", "same", "text/plain")]),
                ),
            ),
            (
                summary("user:me", "Personal"),
                search_reply(
                    json!([]),
                    json!([found_file("f1", "same", "same", "text/plain")]),
                ),
            ),
            (
                summary("org:org", "Company"),
                search_reply(
                    json!([]),
                    json!([found_file("f1", "same", "same", "text/plain")]),
                ),
            ),
        ];
        let hits = search_all("same", &replies, 20);
        // Same name and rank: the drive titles decide, so "Company" comes before "Personal".
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].drive_id, "org:org");
        assert_eq!(hits[1].drive_id, "user:me");
    }

    #[test]
    fn search_hits_carry_path_folder_and_kind_icon() {
        let replies = vec![(
            summary("project:p1", "Apollo"),
            search_reply(
                json!([found_folder("d1", "Art", "Projects/Art")]),
                json!([
                    found_file("f1", "cat.png", "Projects/Art/cat.png", "image/png"),
                    found_file("f2", "song.mp3", "Projects/song.mp3", "audio/mpeg"),
                    found_file("f3", "notes.md", "notes.md", "text/markdown"),
                ]),
            ),
        )];
        let hits = search_all("", &replies, 20);
        let folder = hits
            .iter()
            .find(|h| h.item == ItemRef::Folder("d1".into()))
            .unwrap();
        assert_eq!(folder.path, "Projects/Art");
        assert_eq!(folder.folder, None);
        assert_eq!(folder.icon(), "folder");
        assert_eq!(folder.location(), "Apollo · Projects/Art");
        let image = hits.iter().find(|h| h.name == "cat.png").unwrap();
        assert_eq!(image.folder.as_deref(), Some("f-parent"));
        assert_eq!(image.icon(), "image");
        assert_eq!(image.mime.as_deref(), Some("image/png"));
        let audio = hits.iter().find(|h| h.name == "song.mp3").unwrap();
        assert_eq!(audio.icon(), "music");
        let document = hits.iter().find(|h| h.name == "notes.md").unwrap();
        assert_eq!(document.icon(), "file-text");
    }

    #[test]
    fn search_all_with_no_replies_is_empty() {
        assert!(search_all("cat", &[], 20).is_empty());
    }

    #[test]
    fn drive_search_reads_the_drive_list_once_and_merges_every_drive() {
        let fake = Arc::new(Fake::default());
        fake.ok(
            "GET",
            "/drives",
            json!({"drives": [
                {"id": "user:me", "title": "Personal", "usage": 0, "limit": 0, "permissions": []},
                {"id": "org:org", "title": "Company", "usage": 0, "limit": 0, "permissions": []}
            ]}),
        );
        fake.ok(
            "GET",
            "/drives/user%3Ame/search",
            json!({"folders": [], "files": [found_file("f1", "cat.png", "Pics/cat.png", "image/png")]}),
        );
        fake.ok(
            "GET",
            "/drives/org%3Aorg/search",
            json!({"folders": [found_folder("d1", "Cats", "Cats")], "files": []}),
        );
        let search = DriveSearch::new(fake.clone());

        let (tx, rx) = std::sync::mpsc::channel();
        search.search("cat", 20, move |hits| {
            let _ = tx.send(hits);
        });
        let hits = rx.recv().unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].drive_id, "user:me");
        assert_eq!(hits[1].drive_id, "org:org");

        let (tx, rx) = std::sync::mpsc::channel();
        search.search("cat", 20, move |hits| {
            let _ = tx.send(hits);
        });
        assert_eq!(rx.recv().unwrap().len(), 2);
        let drive_list_reads = fake
            .requests("GET")
            .iter()
            .filter(|(path, _)| path == "/drives")
            .count();
        assert_eq!(drive_list_reads, 1);

        search.forget_drives();
        let (tx, rx) = std::sync::mpsc::channel();
        search.search("cat", 20, move |hits| {
            let _ = tx.send(hits);
        });
        rx.recv().unwrap();
        let drive_list_reads = fake
            .requests("GET")
            .iter()
            .filter(|(path, _)| path == "/drives")
            .count();
        assert_eq!(drive_list_reads, 2);
    }

    #[test]
    fn drive_search_under_the_minimum_length_sends_nothing() {
        let fake = Arc::new(Fake::default());
        let search = DriveSearch::new(fake.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        search.search(" a ", 20, move |hits| {
            let _ = tx.send(hits);
        });
        assert!(rx.recv().unwrap().is_empty());
        assert!(fake.requests("GET").is_empty());
    }

    #[test]
    fn drive_search_skips_a_drive_that_fails() {
        let fake = Arc::new(Fake::default());
        fake.ok(
            "GET",
            "/drives",
            json!({"drives": [
                {"id": "user:me", "title": "Personal"},
                {"id": "org:org", "title": "Company"}
            ]}),
        );
        fake.answer(
            "GET",
            "/drives/user%3Ame/search",
            vec![Err(DriveError::new(Some(500), None, "down"))],
        );
        fake.ok(
            "GET",
            "/drives/org%3Aorg/search",
            json!({"folders": [], "files": [found_file("f1", "cat.png", "cat.png", "image/png")]}),
        );
        let search = DriveSearch::new(fake.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        search.search("cat", 20, move |hits| {
            let _ = tx.send(hits);
        });
        let hits = rx.recv().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].drive_id, "org:org");
    }
}
