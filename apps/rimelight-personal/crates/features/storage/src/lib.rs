//! The Assets page: the shared asset browser (`packages/drive_ui`) on Personal's API.
//!
//! This crate is thin glue. [`PersonalDriveTransport`] sends the drive API's requests through Personal's [`ApiClient`],
//! under `/drive` (the worker mounts the drive API at `/api/drive`). [`AssetsController`] finds the owner's drive, builds
//! the [`DriveController`] for it and the [`UploadQueue`], and decodes the thumbnails of the listing. Every state change
//! calls `notify` on whichever thread made it; the shell reads the state back on its event loop.
//!
//! Plain Rust with no Slint. The page markup is in ui/storage.slint, which composes the parts of `drive_ui`.

use std::collections::{HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use audit_ui::{AuditError, AuditTransport, BytesReply, JsonReply};
#[cfg(not(target_arch = "wasm32"))]
use drive_ui::PartFile;
use drive_ui::upload::{UploadQueue, UploadView};
use drive_ui::{
    DownloadItem, DownloadQueue, DriveController, DriveError, DriveSearch, DriveTransport,
    DriveView, ItemRef, SearchHit, ThumbJob, ThumbQueue,
};
#[cfg(not(target_arch = "wasm32"))]
use rimelight_personal_core::StreamPart;
use rimelight_personal_core::{ApiClient, ApiError};
use serde_json::Value;

/// The page's Slint markup, for the shell's build script (added as `@rimelight_personal_feature_storage`).
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// The largest side of a thumbnail, in pixels.
pub const THUMB_SIDE: u32 = 256;
/// How many decoded thumbnails are kept. When there are more, the ones not on screen are dropped first.
pub const THUMB_CACHE: usize = 256;

/// A decoded thumbnail: RGBA pixels, ready for a slint image on the event loop.
#[derive(Debug)]
pub struct Thumb {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The drive API's transport over Personal's signed [`ApiClient`].
///
/// Paths are relative to the drive API root (`/drives/...`). The client's base is the instance's API base, so the root
/// is `<api base>/drive`, which is `https://<host>/api/drive` on a deployed instance.
pub struct PersonalDriveTransport {
    api: ApiClient,
    /// The drive API's URL root, for [`DriveTransport::content_url`] and [`PersonalDriveTransport::fetch_bytes`].
    root: String,
}

impl PersonalDriveTransport {
    /// `api` must be built on `api_base` (the instance's API base, such as `https://host/api`).
    pub fn new(api: ApiClient, api_base: &str) -> Self {
        Self {
            api,
            root: format!("{}/drive", api_base.trim_end_matches('/')),
        }
    }

    /// Downloads the bytes at `url`, a URL from [`DriveTransport::content_url`] under this transport's root. The session
    /// token is sent, so the request works where a plain image fetch would not.
    pub fn fetch_bytes(
        &self,
        url: &str,
        done: Box<dyn FnOnce(Result<Vec<u8>, DriveError>) + Send>,
    ) {
        let Some(path) = url.strip_prefix(self.root.as_str()) else {
            done(Err(DriveError::new(
                None,
                None,
                "That file is not in the drive.",
            )));
            return;
        };
        self.api.raw(
            "GET",
            &self.api_path(path),
            None,
            Vec::new(),
            move |result| match split(result) {
                Ok((status, bytes)) if (200..300).contains(&status) => done(Ok(bytes)),
                Ok((status, _)) => done(Err(DriveError::new(
                    Some(status),
                    None,
                    "The file could not be loaded.",
                ))),
                Err(error) => done(Err(error)),
            },
        );
    }

    /// The path under the instance's API root that `path` (relative to the drive root) names.
    fn api_path(&self, path: &str) -> String {
        format!("/drive{path}")
    }
}

impl DriveTransport for PersonalDriveTransport {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let (content_type, bytes) = match body {
            Some(value) => (
                Some("application/json"),
                serde_json::to_vec(&value).unwrap_or_default(),
            ),
            None => (None, Vec::new()),
        };
        self.api.raw(
            method,
            &self.api_path(path),
            content_type,
            bytes,
            move |result| reply(json_reply(result)),
        );
    }

    fn put_bytes(
        &self,
        path: &str,
        bytes: Vec<u8>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        // The server counts the body against this header exactly (411 without it, 400 when it differs).
        let length = bytes.len().to_string();
        self.api.raw_with_headers(
            "PUT",
            &self.api_path(path),
            &[
                ("Content-Type", "application/octet-stream"),
                ("Content-Length", length.as_str()),
            ],
            bytes,
            move |result| reply(json_reply(result)),
        );
    }

    /// The absolute URL of `path` under the drive root. An absolute URL passes through unchanged: the public file route
    /// is mounted outside `/api`, so the controller's public base is given as a full URL.
    fn content_url(&self, path: &str) -> String {
        if path.starts_with("https://") || path.starts_with("http://") {
            path.to_owned()
        } else {
            format!("{}{path}", self.root)
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn download(
        &self,
        _path: &str,
        _dest: PathBuf,
        _progress: Box<dyn Fn(u64, u64) + Send>,
        reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
    ) {
        reply(Err(DriveError::new(
            None,
            None,
            "Downloads are not available in the browser.",
        )));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn download(
        &self,
        path: &str,
        dest: PathBuf,
        progress: Box<dyn Fn(u64, u64) + Send>,
        reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
    ) {
        let job = Arc::new(Mutex::new(StreamedFile {
            dest,
            file: None,
            status: 0,
            total: 0,
            received: 0,
            error_body: Vec::new(),
            progress,
            reply: Some(reply),
        }));
        self.api.stream_get(&self.api_path(path), move |part| {
            let outcome = {
                let mut job = job.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                job.step(part)
            };
            match outcome {
                None => ControlFlow::Continue(()),
                Some(result) => {
                    let reply = job
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .reply
                        .take();
                    if let Some(reply) = reply {
                        reply(result);
                    }
                    ControlFlow::Break(())
                }
            }
        });
    }
}

/// The largest error body a failed download keeps. The server's error is a short JSON object.
#[cfg(not(target_arch = "wasm32"))]
const ERROR_BODY_LIMIT: usize = 64 * 1024;

/// The reply of one download.
#[cfg(not(target_arch = "wasm32"))]
type DownloadReply = Box<dyn FnOnce(Result<(), DriveError>) + Send>;

/// One streamed download, fed one part at a time by [`ApiClient::stream_get`]. The part file is kept only while the
/// body is arriving; any failure drops it, which removes it. Native only: the web has no file to write.
#[cfg(not(target_arch = "wasm32"))]
struct StreamedFile {
    dest: PathBuf,
    file: Option<PartFile>,
    status: u16,
    /// The `Content-Length` of the reply, or zero when it sent none.
    total: u64,
    received: u64,
    /// The start of the body of a non-2xx reply, for its JSON error.
    error_body: Vec<u8>,
    progress: Box<dyn Fn(u64, u64) + Send>,
    reply: Option<DownloadReply>,
}

#[cfg(not(target_arch = "wasm32"))]
impl StreamedFile {
    /// Takes one part of the stream. Returns the outcome once the download is over.
    fn step(&mut self, part: Result<StreamPart, ApiError>) -> Option<Result<(), DriveError>> {
        match part {
            Err(error) => Some(self.abort(api_error(error))),
            Ok(StreamPart::Head { status, length }) => {
                self.status = status;
                self.total = length.unwrap_or(0);
                if !(200..300).contains(&status) {
                    return None;
                }
                match PartFile::create(&self.dest) {
                    Ok(file) => {
                        self.file = Some(file);
                        (self.progress)(0, self.total);
                        None
                    }
                    Err(error) => Some(self.abort(save_error(error))),
                }
            }
            Ok(StreamPart::Chunk(bytes)) => {
                if self.file.is_none() {
                    if self.error_body.len() < ERROR_BODY_LIMIT {
                        self.error_body.extend_from_slice(&bytes);
                    }
                    return None;
                }
                let written = match self.file.as_mut() {
                    Some(file) => file.write(&bytes),
                    None => Ok(()),
                };
                match written {
                    Err(error) => Some(self.abort(save_error(error))),
                    Ok(()) => {
                        self.received += bytes.len() as u64;
                        (self.progress)(self.received, self.total);
                        None
                    }
                }
            }
            Ok(StreamPart::End) => Some(self.finish()),
        }
    }

    /// Drops the part file (which removes it) and gives the error.
    fn abort(&mut self, error: DriveError) -> Result<(), DriveError> {
        self.file = None;
        Err(error)
    }

    fn finish(&mut self) -> Result<(), DriveError> {
        if !(200..300).contains(&self.status) {
            let body: Value = serde_json::from_slice(&self.error_body).unwrap_or(Value::Null);
            let fallback = format!("HTTP {}", self.status);
            self.file = None;
            return Err(DriveError::from_body(Some(self.status), &body, &fallback));
        }
        match self.file.take() {
            Some(file) => file.finish().map_err(save_error),
            None => Err(DriveError::new(
                None,
                None,
                "The download ended before any data arrived.",
            )),
        }
    }
}

/// A transport error as a drive error, keeping the server's code and message when it sent them.
#[cfg(not(target_arch = "wasm32"))]
fn api_error(error: ApiError) -> DriveError {
    match error {
        ApiError::Status { code, body } => {
            let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            DriveError::from_body(Some(code), &value, "The download failed.")
        }
        ApiError::Transport(message) | ApiError::Decode(message) => {
            DriveError::new(None, None, message)
        }
    }
}

/// A failure writing the file, as a drive error.
#[cfg(not(target_arch = "wasm32"))]
fn save_error(error: std::io::Error) -> DriveError {
    DriveError::new(None, None, format!("Could not save the file: {error}"))
}

/// The path prefix of every origin-rooted path the admin routes pass: the API root.
const API_PREFIX: &str = "/api";

/// The API's transport for the controllers that take origin-rooted paths: `drive_ui::admin::TagsAdmin` (`/api/admin/tags`)
/// and `audit_ui::AuditController` (`/api/admin/audit`). The client is built on the API base (`<origin>/api`), so the
/// leading `/api` is dropped before a request. The origin is kept for [`DriveTransport::content_url`].
pub struct PersonalOriginTransport {
    api: ApiClient,
    /// The instance origin, such as `https://host`, without a trailing slash.
    origin: String,
}

impl PersonalOriginTransport {
    /// `api` must be built on `<origin>/api`.
    pub fn new(api: ApiClient, origin: &str) -> Self {
        Self {
            api,
            origin: origin.trim_end_matches('/').to_owned(),
        }
    }

    /// The path under the API root that the origin-rooted `path` names. `None` when `path` is not under `/api`.
    fn api_path(path: &str) -> Option<&str> {
        path.strip_prefix(API_PREFIX)
            .filter(|rest| rest.starts_with('/'))
    }
}

/// The answer for a path that is not under the API root.
fn not_on_api() -> DriveError {
    DriveError::new(None, None, "That request is not on the API.")
}

impl DriveTransport for PersonalOriginTransport {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let Some(api_path) = Self::api_path(path) else {
            reply(Err(not_on_api()));
            return;
        };
        let (content_type, bytes) = match body {
            Some(value) => (
                Some("application/json"),
                serde_json::to_vec(&value).unwrap_or_default(),
            ),
            None => (None, Vec::new()),
        };
        self.api
            .raw(method, api_path, content_type, bytes, move |result| {
                reply(json_reply(result))
            });
    }

    fn put_bytes(
        &self,
        path: &str,
        bytes: Vec<u8>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let Some(api_path) = Self::api_path(path) else {
            reply(Err(not_on_api()));
            return;
        };
        // The server counts the body against this header exactly (411 without it, 400 when it differs).
        let length = bytes.len().to_string();
        self.api.raw_with_headers(
            "PUT",
            api_path,
            &[
                ("Content-Type", "application/octet-stream"),
                ("Content-Length", length.as_str()),
            ],
            bytes,
            move |result| reply(json_reply(result)),
        );
    }

    /// The absolute URL of an origin-rooted `path`. An absolute URL passes through unchanged.
    fn content_url(&self, path: &str) -> String {
        if path.starts_with("https://") || path.starts_with("http://") {
            path.to_owned()
        } else {
            format!("{}{path}", self.origin)
        }
    }

    fn download(
        &self,
        _path: &str,
        _dest: PathBuf,
        _progress: Box<dyn Fn(u64, u64) + Send>,
        reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
    ) {
        reply(Err(DriveError::new(
            None,
            None,
            "Downloads are not supported for this request.",
        )));
    }
}

impl PersonalOriginTransport {
    /// One audit request with an optional JSON body, answered with its JSON or the server's error.
    fn audit_json(&self, method: &str, path: &str, body: Option<Value>, reply: JsonReply) {
        let Some(api_path) = Self::api_path(path) else {
            reply(Err(not_on_api_audit()));
            return;
        };
        let (content_type, bytes) = match body {
            Some(value) => (
                Some("application/json"),
                serde_json::to_vec(&value).unwrap_or_default(),
            ),
            None => (None, Vec::new()),
        };
        self.api
            .raw(method, api_path, content_type, bytes, move |result| {
                reply(json_reply(result).map_err(audit_error));
            });
    }
}

/// The audit controller's answer for a path that is not under the API root.
fn not_on_api_audit() -> AuditError {
    AuditError::new(None, None, "That request is not on the API.")
}

impl AuditTransport for PersonalOriginTransport {
    fn get(&self, path: &str, reply: JsonReply) {
        self.audit_json("GET", path, None, reply);
    }

    fn get_bytes(&self, path: &str, reply: BytesReply) {
        let Some(api_path) = Self::api_path(path) else {
            reply(Err(not_on_api_audit()));
            return;
        };
        self.api
            .raw("GET", api_path, None, Vec::new(), move |result| {
                let outcome = match split(result) {
                    Ok((status, bytes)) if (200..300).contains(&status) => Ok(bytes),
                    Ok((status, body)) => {
                        let value: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        Err(DriveError::from_body(
                            Some(status),
                            &value,
                            "The export failed.",
                        ))
                    }
                    Err(error) => Err(error),
                };
                reply(outcome.map_err(audit_error));
            });
    }

    fn put(&self, path: &str, body: Value, reply: JsonReply) {
        self.audit_json("PUT", path, Some(body), reply);
    }

    fn post(&self, path: &str, body: Value, reply: JsonReply) {
        self.audit_json("POST", path, Some(body), reply);
    }
}

/// The audit controller's error for a drive error: the same status, code and text.
fn audit_error(error: DriveError) -> AuditError {
    AuditError::new(error.status, error.code.as_deref(), error.message)
}

/// The transport's view of an answer: a non-2xx status or a failed request becomes a [`DriveError`].
fn split(result: Result<(u16, Vec<u8>), ApiError>) -> Result<(u16, Vec<u8>), DriveError> {
    match result {
        Ok(answer) => Ok(answer),
        Err(ApiError::Status { code, body }) => {
            let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            Err(DriveError::from_body(
                Some(code),
                &value,
                "The request failed.",
            ))
        }
        Err(ApiError::Transport(message) | ApiError::Decode(message)) => {
            Err(DriveError::new(None, None, message))
        }
    }
}

/// A JSON answer: the body of a 2xx reply (empty becomes `null`), or the server's error.
fn json_reply(result: Result<(u16, Vec<u8>), ApiError>) -> Result<Value, DriveError> {
    let (status, bytes) = split(result)?;
    if (200..300).contains(&status) {
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_slice(&bytes).map_err(|error| {
            DriveError::new(Some(status), None, format!("unexpected response: {error}"))
        });
    }
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Err(DriveError::from_body(
        Some(status),
        &value,
        "The request failed.",
    ))
}

/// The id and title of the owner's drive: the first drive in `GET /drives` whose id starts with `user:`. The title is empty
/// when the list has none.
fn owner_drive(list: &Value) -> Result<(String, String), DriveError> {
    list.get("drives")
        .and_then(Value::as_array)
        .and_then(|drives| {
            drives.iter().find_map(|drive| {
                let id = drive.get("id").and_then(Value::as_str)?;
                id.starts_with("user:").then(|| {
                    let title = drive
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    (id.to_owned(), title.to_owned())
                })
            })
        })
        .ok_or_else(|| DriveError::new(None, None, "No personal drive was found for this account."))
}

/// Takes the pending reveal, when it is for `drive_id`.
fn take_reveal(pending: &Mutex<Option<Reveal>>, drive_id: &str) -> Option<Reveal> {
    let mut slot = pending.lock().unwrap_or_else(|p| p.into_inner());
    if slot
        .as_ref()
        .is_some_and(|reveal| reveal.drive_id == drive_id)
    {
        slot.take()
    } else {
        None
    }
}

/// Opens the reveal's folder (which loads the drive), then selects and inspects the item.
fn apply_reveal(controller: &DriveController, reveal: Reveal) {
    controller.open_folder(reveal.folder);
    controller.select(reveal.item.clone());
    controller.inspect(Some(reveal.item));
}

/// Decodes a thumbnail the server sent (webp, jpeg, png and the like) to RGBA at most [`THUMB_SIDE`] on each side.
fn decode_thumb(bytes: &[u8]) -> Option<Thumb> {
    let picture = rimelight_picture::load_bytes(bytes).ok()?;
    let small = picture.thumbnail(THUMB_SIDE);
    Some(Thumb {
        width: small.w,
        height: small.h,
        rgba: small.rgba,
    })
}

/// The fetch of the thumbnail at `url` for file `key`, asked in `generation`. It decodes the bytes and keeps the thumbnail.
/// A failure counts against the file (see [`THUMB_TRIES`]).
fn thumb_job(
    generation: u64,
    url: String,
    key: String,
    thumbs: Arc<Mutex<Thumbs>>,
    notify: Notify,
) -> ThumbJob {
    ThumbJob {
        generation,
        url,
        done: Box::new(move |result: Result<Vec<u8>, DriveError>| {
            let decoded = result.ok().and_then(|bytes| decode_thumb(&bytes));
            {
                let mut store = thumbs.lock().unwrap_or_else(|p| p.into_inner());
                store.pending.remove(&key);
                match decoded {
                    Some(thumb) => {
                        if store.ready.len() >= THUMB_CACHE {
                            // Drop what is off screen. The ones on screen stay, so they are not asked again.
                            let visible = std::mem::take(&mut store.visible);
                            store.ready.retain(|id, _| visible.contains(id));
                            store.visible = visible;
                        }
                        store.ready.insert(key, Arc::new(thumb));
                    }
                    None => *store.failures.entry(key).or_insert(0) += 1,
                }
            }
            notify();
        }),
    }
}

/// Makes the missing thumbnail of file `id` on a worker thread (the controller downloads the original and stores the
/// thumbnail), then queues its fetch. A failure counts against the file, so the next visible-range change tries again.
fn spawn_backfill(
    controller: DriveController,
    queue: ThumbQueue,
    thumbs: Arc<Mutex<Thumbs>>,
    notify: Notify,
    generation: u64,
    id: String,
) {
    std::thread::spawn(move || {
        let stored = controller.backfill_thumb(&id).is_ok();
        let url = if stored {
            controller.thumb_url(&id)
        } else {
            None
        };
        match url {
            Some(url) => queue.push(vec![thumb_job(generation, url, id, thumbs, notify)]),
            None => {
                {
                    let mut store = thumbs.lock().unwrap_or_else(|p| p.into_inner());
                    store.pending.remove(&id);
                    *store.failures.entry(id).or_insert(0) += 1;
                }
                notify();
            }
        }
    });
}

/// The thumbnails of the listing: decoded ones, the ones being fetched, the failed attempts per file (a file is not tried
/// again after [`THUMB_TRIES`]), and the ones on screen as the window last reported them.
#[derive(Default)]
struct Thumbs {
    ready: HashMap<String, Arc<Thumb>>,
    pending: HashSet<String>,
    failures: HashMap<String, u8>,
    visible: HashSet<String>,
    /// The listing the thumbnails are asked for: its folder, trash and query. A change of it is a new `generation`.
    scope: String,
    generation: u64,
}

/// How many times a thumbnail that failed is tried again (on a later visible-range change).
const THUMB_TRIES: u8 = 3;

type Notify = Arc<dyn Fn() + Send + Sync>;

/// An item to reveal on the Assets page: the folder to open, then the item to select and inspect.
struct Reveal {
    drive_id: String,
    folder: Option<String>,
    item: ItemRef,
}

/// The Assets page state: the owner's drive, its controller, the upload queue and the thumbnails. Cheap to share.
pub struct AssetsController {
    transport: Arc<PersonalDriveTransport>,
    /// The public file route's full URL prefix, such as `https://host/public/drive`.
    public_base: String,
    /// Set once the owner's drive is found. Until then the page shows the startup error or "Loading".
    drive: Arc<OnceLock<DriveController>>,
    uploads: UploadQueue,
    /// The downloads in flight. App-wide, so the transfers panel shows them on every page.
    downloads: DownloadQueue,
    thumbs: Arc<Mutex<Thumbs>>,
    /// The thumbnail fetches, a few at a time.
    thumb_queue: ThumbQueue,
    notify: Notify,
    /// True while the owner's drive is being looked up, so two activations do not look it up twice.
    looking_up: Arc<AtomicBool>,
    /// Why the drive could not be opened, when the last lookup failed. Empty otherwise.
    startup_error: Arc<Mutex<String>>,
    /// The app-wide drive search (the command palette's drive rows). Its drive list is read once per session.
    search: DriveSearch,
    /// A reveal asked before the owner's drive was found. It is applied when the drive opens.
    pending_reveal: Arc<Mutex<Option<Reveal>>>,
}

impl AssetsController {
    /// `api` is built on `api_base` (the instance's API base, such as `https://host/api`). `origin` is the instance's
    /// origin (`https://host`); public files are served under `<origin>/public/drive`. `state_dir` holds the uploads in
    /// flight, so they resume after a restart: they resume as soon as this is built. `notify` runs after every change, on
    /// whichever thread made it.
    pub fn new(
        api: ApiClient,
        api_base: &str,
        origin: &str,
        state_dir: PathBuf,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let notify: Notify = Arc::new(notify);
        let transport = Arc::new(PersonalDriveTransport::new(api, api_base));
        let search = DriveSearch::new(transport.clone());
        let drive: Arc<OnceLock<DriveController>> = Arc::new(OnceLock::new());
        let downloads = DownloadQueue::new(transport.clone(), notify.clone());
        let thumb_queue = {
            let transport = transport.clone();
            ThumbQueue::new(Arc::new(
                move |url: String, reply: Box<dyn FnOnce(Result<Vec<u8>, DriveError>) + Send>| {
                    transport.fetch_bytes(&url, reply)
                },
            ))
        };

        // An upload that finishes adds a file to the listing, so the drive reloads when one reports as finished.
        let uploads = {
            let drive = drive.clone();
            let notify = notify.clone();
            UploadQueue::new(transport.clone(), state_dir, move |view: UploadView| {
                if !view.finished.is_empty()
                    && let Some(controller) = drive.get()
                {
                    controller.refresh();
                }
                notify();
            })
        };
        uploads.resume_pending();

        Self {
            transport,
            public_base: format!("{}/public/drive", origin.trim_end_matches('/')),
            drive,
            uploads,
            downloads,
            thumbs: Arc::new(Mutex::new(Thumbs::default())),
            thumb_queue,
            notify,
            looking_up: Arc::new(AtomicBool::new(false)),
            startup_error: Arc::new(Mutex::new(String::new())),
            search,
            pending_reveal: Arc::new(Mutex::new(None)),
        }
    }

    /// Opens the owner's drive the first time, then reloads it. The shell calls this when the Assets route shows.
    pub fn activate(&self) {
        match self.drive.get() {
            Some(controller) => controller.refresh(),
            None => self.find_drive(),
        }
    }

    /// The app-wide drive search (the command palette's drive rows): asks every drive the caller can view for `query`, and
    /// runs `done` once with at most `cap` hits. `done` may run on any thread.
    pub fn search_drives(
        &self,
        query: &str,
        cap: usize,
        done: impl FnOnce(Vec<SearchHit>) + Send + 'static,
    ) {
        self.search.search(query, cap, done);
    }

    /// Reveals `item` in folder `folder` of drive `drive_id` on the Assets page: the folder opens, then the item is selected
    /// and inspected. Call it after the Assets route is shown. While the owner's drive is still being found, the reveal waits
    /// for it. Returns false when `drive_id` is not the owner's drive (the only one this page shows).
    pub fn reveal(&self, drive_id: &str, folder: Option<String>, item: ItemRef) -> bool {
        let reveal = Reveal {
            drive_id: drive_id.to_owned(),
            folder,
            item,
        };
        match self.drive.get() {
            Some(controller) if controller.drive_id() == drive_id => {
                apply_reveal(controller, reveal);
                true
            }
            Some(_) => false,
            None => {
                *self
                    .pending_reveal
                    .lock()
                    .unwrap_or_else(|p| p.into_inner()) = Some(reveal);
                true
            }
        }
    }

    /// Asks `GET /drives` for the owner's drive, then builds its controller and loads it.
    fn find_drive(&self) {
        if self.looking_up.swap(true, Ordering::SeqCst) {
            return;
        }
        let transport = self.transport.clone();
        let drive = self.drive.clone();
        let looking_up = self.looking_up.clone();
        let startup_error = self.startup_error.clone();
        let notify = self.notify.clone();
        let public_base = self.public_base.clone();
        let pending_reveal = self.pending_reveal.clone();
        let uploads = self.uploads.clone();
        let downloads = self.downloads.clone();
        self.transport.request(
            "GET",
            "/drives",
            None,
            Box::new(move |result| {
                match result.and_then(|list| owner_drive(&list)) {
                    Ok((id, title)) => {
                        let controller = DriveController::new(
                            transport,
                            id.clone(),
                            title,
                            notify.clone(),
                            downloads,
                        );
                        controller.set_public_base(public_base);
                        controller.set_upload_queue(uploads);
                        // Stored before the load starts, so a reply that lands at once sees the controller.
                        let _ = drive.set(controller.clone());
                        match take_reveal(&pending_reveal, &id) {
                            // Opening the folder loads the drive, so the drive is not loaded twice.
                            Some(reveal) => apply_reveal(&controller, reveal),
                            None => controller.load(),
                        }
                    }
                    Err(error) => {
                        *startup_error.lock().unwrap_or_else(|p| p.into_inner()) = error.message;
                        looking_up.store(false, Ordering::SeqCst);
                        notify();
                    }
                }
            }),
        );
    }

    /// The owner's drive controller, once it is found.
    pub fn controller(&self) -> Option<DriveController> {
        self.drive.get().cloned()
    }

    /// The drive's view, once the drive is found.
    pub fn view(&self) -> Option<DriveView> {
        self.drive.get().map(DriveController::view)
    }

    /// The uploads in the queue.
    pub fn uploads(&self) -> UploadView {
        self.uploads.view()
    }

    /// The upload queue itself, for the page's pause, resume, retry, cancel and name actions.
    pub fn upload_queue(&self) -> UploadQueue {
        self.uploads.clone()
    }

    /// The downloads in flight, for the transfers panel. They outlive the Assets page.
    pub fn downloads(&self) -> Vec<DownloadItem> {
        self.downloads.items()
    }

    /// Why the drive could not be opened, or empty.
    pub fn startup_error(&self) -> String {
        self.startup_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Uploads `paths` (files and folders, folder trees recreated) into the open folder of the drive. False until the drive
    /// is found.
    pub fn upload_paths(&self, paths: &[PathBuf]) -> bool {
        let Some(controller) = self.drive.get() else {
            return false;
        };
        controller.upload_paths(paths.to_vec());
        true
    }

    /// Queues `paths` to upload into the root of the owner's drive, whatever folder is open. False until the drive is found.
    pub fn upload_to_root(&self, paths: &[PathBuf]) -> bool {
        let Some(controller) = self.drive.get() else {
            return false;
        };
        let drive_id = controller.drive_id();
        for path in paths {
            self.uploads.enqueue(drive_id.clone(), None, path.clone());
        }
        true
    }

    /// The decoded thumbnail of file `id`, if it has been loaded.
    pub fn thumb(&self, id: &str) -> Option<Arc<Thumb>> {
        self.thumbs().ready.get(id).cloned()
    }

    /// Starts loading the thumbnails of the listing's files `first..=last` (indices into the files the window shows), the
    /// ones the grid or list is showing. Out-of-range bounds are clamped, and an empty range asks for nothing.
    pub fn ensure_thumb_range(&self, first: i32, last: i32) {
        let Some(view) = self.view() else {
            return;
        };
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
        self.ensure_thumbs(&ids);
    }

    /// Starts loading the thumbnails of the files `ids`, the ones on screen. Files that have one, are loading, or failed
    /// are skipped. Each arrives through `notify`. `ids` becomes the set kept in the cache.
    pub fn ensure_thumbs(&self, ids: &[String]) {
        let Some(controller) = self.drive.get() else {
            return;
        };
        let generation = self.thumb_generation(&controller.view());
        self.thumbs().visible = ids.iter().cloned().collect();
        for id in ids {
            if !self.claim_thumb(id) {
                continue;
            }
            match controller.thumb_url(id) {
                Some(url) => self.thumb_queue.push(vec![thumb_job(
                    generation,
                    url,
                    id.clone(),
                    self.thumbs.clone(),
                    self.notify.clone(),
                )]),
                None if controller.thumb_backfill_wanted(id) => spawn_backfill(
                    controller.clone(),
                    self.thumb_queue.clone(),
                    self.thumbs.clone(),
                    self.notify.clone(),
                    generation,
                    id.clone(),
                ),
                // No thumbnail on the server and none to make: nothing is loading any more.
                None => {
                    self.thumbs().pending.remove(id);
                }
            }
        }
    }

    /// The generation the thumbnails of `view`'s listing are asked in. A new listing (another folder, the trash, or a
    /// search) is a new generation: the fetches still waiting for the old one are dropped, and their files are no longer
    /// pending.
    fn thumb_generation(&self, view: &DriveView) -> u64 {
        let scope = format!("{:?}|{}|{}", view.folder, view.trash, view.query);
        let mut thumbs = self.thumbs();
        if thumbs.scope != scope {
            thumbs.scope = scope;
            thumbs.generation += 1;
            thumbs.pending.clear();
            self.thumb_queue.set_generation(thumbs.generation);
        }
        thumbs.generation
    }

    /// Marks file `id` as being loaded. False when it already has a thumbnail, is loading, or failed.
    fn claim_thumb(&self, id: &str) -> bool {
        let mut thumbs = self.thumbs();
        if thumbs.ready.contains_key(id)
            || thumbs.failures.get(id).copied().unwrap_or(0) >= THUMB_TRIES
        {
            return false;
        }
        thumbs.pending.insert(id.to_owned())
    }

    fn thumbs(&self) -> MutexGuard<'_, Thumbs> {
        self.thumbs.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_owner_drive_is_the_first_user_drive() {
        let list = json!({ "drives": [
            { "id": "space:1", "title": "Team" },
            { "id": "user:abc", "title": "Mine" },
            { "id": "user:def", "title": "Other" },
        ]});
        assert_eq!(
            owner_drive(&list).unwrap(),
            ("user:abc".to_owned(), "Mine".to_owned())
        );
        assert!(owner_drive(&json!({ "drives": [] })).is_err());
    }

    #[test]
    fn content_urls_under_the_root_and_absolute_ones_pass_through() {
        let transport =
            PersonalDriveTransport::new(ApiClient::new("https://host/api/"), "https://host/api");
        assert_eq!(
            transport.content_url("/drives/user:x/files/f/thumb"),
            "https://host/api/drive/drives/user:x/files/f/thumb"
        );
        assert_eq!(
            transport.content_url("https://host/public/drive/a/b/c"),
            "https://host/public/drive/a/b/c"
        );
    }

    #[test]
    fn origin_paths_drop_the_api_prefix_and_keep_the_query() {
        assert_eq!(
            PersonalOriginTransport::api_path("/api/admin/tags"),
            Some("/admin/tags")
        );
        assert_eq!(
            PersonalOriginTransport::api_path("/api/admin/audit?area=drive&limit=50"),
            Some("/admin/audit?area=drive&limit=50")
        );
        assert_eq!(PersonalOriginTransport::api_path("/apix/admin"), None);
        assert_eq!(PersonalOriginTransport::api_path("/drive/x"), None);
    }

    #[test]
    fn an_error_body_becomes_the_drive_error() {
        let body = br#"{"error":"name_taken","suggestion":"Photos (2)"}"#.to_vec();
        let error = json_reply(Ok((409, body))).unwrap_err();
        assert_eq!(error.status, Some(409));
        assert!(error.is_name_taken());
        assert_eq!(json_reply(Ok((200, Vec::new()))).unwrap(), Value::Null);
    }
}
