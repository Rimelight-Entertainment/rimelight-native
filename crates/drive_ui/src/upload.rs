//! The upload queue: resumable multipart uploads of files from disk, each with a thumbnail and media details.
//!
//! Plain Rust with no Slint. [`UploadQueue`] reads each file from disk one part at a time (seek, read `partBytes`,
//! send), at most [`MAX_CONCURRENT_FILES`] files at once, and the parts of one file in order. A file in flight is saved
//! as a small JSON record in the state directory, so [`UploadQueue::resume_pending`] can pick it up after a restart and
//! send only the parts the server does not have.
//!
//! Threading follows the drive controller: a [`DriveTransport`] may answer on another thread or inside the call. Each
//! file runs on its own worker thread, which waits for each transport reply in turn. The state lock is never held
//! across a transport call or an `on_change` call. Each change reports a snapshot taken after the lock is released, so
//! snapshots from different threads can arrive out of order; each one is complete.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use rimelight_picture::Picture;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{DriveError, DriveTransport, enc};

/// Files uploading at once.
pub const MAX_CONCURRENT_FILES: usize = 2;
/// Retries for a failed part, after the first attempt.
pub const PART_RETRIES: u32 = 3;
/// The wait before the first retry. Each retry waits twice as long as the one before.
const RETRY_BACKOFF: Duration = Duration::from_millis(500);
/// Part size used only if the server omits `partBytes` (it does not, in practice).
const FALLBACK_PART_BYTES: u64 = 50 * 1024 * 1024;
/// Largest side of a generated thumbnail, in pixels.
const THUMB_SIDE: u32 = 256;
/// Where in the video the poster frame is taken, as a fraction of its length.
const POSTER_FRACTION: f64 = 0.1;

// ---------------------------------------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------------------------------------

/// Where one upload is. `NameConflict` carries the server's suggested free name, when it sent one.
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
    /// Queued, uploading or paused: the upload is still going, so the transfers panel offers Pause and Cancel for it.
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Uploading | Self::Paused)
    }
}

/// One upload, as the page shows it. `bytes_sent` counts the parts the server has accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadItem {
    pub id: u64,
    pub name: String,
    pub drive_id: String,
    pub bytes_sent: u64,
    pub size: u64,
    pub state: UploadState,
    /// A problem with the upload's thumbnail that did not fail the upload (the thumbnail was not stored, or none could be
    /// made). Set before the upload finishes, so it arrives with the finished report.
    pub thumb_warning: Option<String>,
}

/// Every upload in the queue, in the order they were added. An upload leaves the queue when it is Done.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UploadView {
    pub items: Vec<UploadItem>,
    /// The uploads that finished (state Done) since the previous change, each once. Only the change notice carries them;
    /// [`UploadQueue::view`] leaves them empty. A listing that holds the file reloads when this is not empty.
    pub finished: Vec<UploadItem>,
}

/// What an upload needs to be resumed after a restart. Saved as JSON in the state directory, one file per upload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpload {
    pub drive_id: String,
    pub file_id: String,
    pub path: PathBuf,
    /// The file's size and modification time (milliseconds since the Unix epoch) when the upload began.
    pub size: u64,
    pub mtime: u64,
    pub part_bytes: u64,
    pub total_parts: u32,
}

// ---------------------------------------------------------------------------------------------------------------------
// The queue
// ---------------------------------------------------------------------------------------------------------------------

type OnChange = Arc<dyn Fn(UploadView) + Send + Sync>;

/// One item of the queue, as the controller keeps it.
struct Item {
    id: u64,
    name: String,
    drive_id: String,
    folder_id: Option<String>,
    path: PathBuf,
    size: u64,
    mtime: u64,
    file_id: Option<String>,
    part_bytes: u64,
    total_parts: u32,
    done_parts: BTreeSet<u32>,
    bytes_sent: u64,
    state: UploadState,
    /// A worker thread is running this upload.
    running: bool,
    /// Resumed from disk: the server's received parts are read before anything is sent.
    needs_status: bool,
    thumb_warning: Option<String>,
}

impl Item {
    fn public(&self) -> UploadItem {
        UploadItem {
            id: self.id,
            name: self.name.clone(),
            drive_id: self.drive_id.clone(),
            bytes_sent: self.bytes_sent,
            size: self.size,
            state: self.state.clone(),
            thumb_warning: self.thumb_warning.clone(),
        }
    }
}

#[derive(Default)]
struct State {
    items: Vec<Item>,
    /// Uploads that finished and wait for the next change notice.
    finished: Vec<UploadItem>,
    next_id: u64,
}

/// A worker's copy of what it needs from an [`Item`].
#[derive(Clone)]
struct Job {
    drive_id: String,
    folder_id: Option<String>,
    name: String,
    path: PathBuf,
    size: u64,
    mtime: u64,
    file_id: Option<String>,
    part_bytes: u64,
    total_parts: u32,
    done: BTreeSet<u32>,
    needs_status: bool,
}

/// The server's answer to a create.
struct CreatedUpload {
    file_id: String,
    part_bytes: u64,
    total_parts: u32,
}

struct Inner {
    transport: Arc<dyn DriveTransport>,
    state_dir: PathBuf,
    on_change: OnChange,
    backoff: Duration,
    state: Mutex<State>,
}

/// The upload queue. Clone it freely: every clone shares the same queue.
#[derive(Clone)]
pub struct UploadQueue {
    inner: Arc<Inner>,
}

impl UploadQueue {
    /// `state_dir` holds one JSON record per upload in flight (it is created when needed). `on_change` runs after every
    /// change, on whichever thread made it.
    pub fn new(
        transport: Arc<dyn DriveTransport>,
        state_dir: impl Into<PathBuf>,
        on_change: impl Fn(UploadView) + Send + Sync + 'static,
    ) -> Self {
        Self::build(
            transport,
            state_dir.into(),
            Arc::new(on_change),
            RETRY_BACKOFF,
        )
    }

    fn build(
        transport: Arc<dyn DriveTransport>,
        state_dir: PathBuf,
        on_change: OnChange,
        backoff: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                transport,
                state_dir,
                on_change,
                backoff,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// A snapshot of the queue. The finished uploads are not in it: they are reported once, in the change notice.
    pub fn view(&self) -> UploadView {
        let st = self.lock();
        UploadView {
            items: st.items.iter().map(Item::public).collect(),
            finished: Vec::new(),
        }
    }

    /// Adds `path` to upload into `folder_id` (`None` for the drive root). Returns the item's id. A file that cannot be
    /// read is added as `Failed` right away.
    pub fn enqueue(
        &self,
        drive_id: impl Into<String>,
        folder_id: Option<String>,
        path: impl Into<PathBuf>,
    ) -> u64 {
        let path: PathBuf = path.into();
        let name = path
            .file_name()
            .map_or_else(|| "upload".to_owned(), |n| n.to_string_lossy().into_owned());
        let (size, mtime, state) = match file_stamp(&path) {
            Some((size, mtime)) => (size, mtime, UploadState::Queued),
            None => (
                0,
                0,
                UploadState::Failed(format!("Could not read {}.", path.display())),
            ),
        };
        let id = {
            let mut st = self.lock();
            st.next_id += 1;
            let id = st.next_id;
            st.items.push(Item {
                id,
                name,
                drive_id: drive_id.into(),
                folder_id,
                path,
                size,
                mtime,
                file_id: None,
                part_bytes: 0,
                total_parts: 0,
                done_parts: BTreeSet::new(),
                bytes_sent: 0,
                state,
                running: false,
                needs_status: false,
                thumb_warning: None,
            });
            id
        };
        self.emit();
        self.pump();
        id
    }

    /// Reloads the uploads saved in the state directory. Each one whose local file still matches its saved size and
    /// modification time is queued; the server's received parts are read when it starts. The others are aborted on
    /// the server and dropped. Runs on a background thread.
    pub fn resume_pending(&self) {
        let queue = self.clone();
        thread::spawn(move || queue.load_pending());
    }

    /// Stops an upload after its current part. Its server-side upload is kept, so it can be resumed.
    pub fn pause(&self, id: u64) {
        self.set_state(
            id,
            |s| matches!(s, UploadState::Queued | UploadState::Uploading),
            UploadState::Paused,
        );
    }

    /// Restarts a paused upload.
    pub fn resume(&self, id: u64) {
        if self.set_state(
            id,
            |s| matches!(s, UploadState::Paused),
            UploadState::Queued,
        ) {
            self.pump();
        }
    }

    /// Queues an upload that failed again, from the part it stopped at.
    pub fn retry(&self, id: u64) {
        if self.set_state(
            id,
            |s| matches!(s, UploadState::Failed(_)),
            UploadState::Queued,
        ) {
            self.pump();
        }
    }

    /// Removes an upload. Its server-side upload is aborted (`DELETE`) and its record deleted. A finished upload has
    /// already left the queue, so there is nothing to cancel for it.
    pub fn cancel(&self, id: u64) {
        let removed = {
            let mut st = self.lock();
            let position = st.items.iter().position(|i| i.id == id);
            position.map(|p| st.items.remove(p))
        };
        let Some(item) = removed else {
            return;
        };
        self.emit();
        if let Some(file_id) = item.file_id.clone() {
            let queue = self.clone();
            let drive_id = item.drive_id.clone();
            thread::spawn(move || queue.abort_remote(&drive_id, &file_id));
        }
    }

    /// Retries a name conflict with the name the server suggested.
    pub fn accept_suggestion(&self, id: u64) {
        let suggestion = self
            .with_item(id, |item| match &item.state {
                UploadState::NameConflict {
                    suggestion: Some(name),
                } => Some(name.clone()),
                _ => None,
            })
            .flatten();
        if let Some(name) = suggestion {
            self.retry_with_name(id, name);
        }
    }

    /// Retries a name conflict with `name`. A blank name does nothing.
    pub fn rename_and_retry(&self, id: u64, name: impl Into<String>) {
        let name: String = name.into();
        let name = name.trim().to_owned();
        if !name.is_empty() {
            self.retry_with_name(id, name);
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Queue mechanics
    // -----------------------------------------------------------------------------------------------------------------

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn with_item<T>(&self, id: u64, f: impl FnOnce(&mut Item) -> T) -> Option<T> {
        let mut st = self.lock();
        st.items.iter_mut().find(|i| i.id == id).map(f)
    }

    fn emit(&self) {
        let view = {
            let mut st = self.lock();
            UploadView {
                items: st.items.iter().map(Item::public).collect(),
                finished: std::mem::take(&mut st.finished),
            }
        };
        (self.inner.on_change)(view);
    }

    /// Changes the state of item `id` if `allowed` accepts its current state. Returns whether it changed.
    fn set_state(&self, id: u64, allowed: fn(&UploadState) -> bool, next: UploadState) -> bool {
        let changed = self
            .with_item(id, |item| {
                if allowed(&item.state) {
                    item.state = next;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if changed {
            self.emit();
        }
        changed
    }

    fn retry_with_name(&self, id: u64, name: String) {
        let changed = self
            .with_item(id, |item| {
                if matches!(item.state, UploadState::NameConflict { .. }) {
                    item.name = name;
                    item.state = UploadState::Queued;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if changed {
            self.emit();
            self.pump();
        }
    }

    /// Starts queued uploads until [`MAX_CONCURRENT_FILES`] are running.
    fn pump(&self) {
        let started: Vec<u64> = {
            let mut st = self.lock();
            let running = st.items.iter().filter(|i| i.running).count();
            let mut free = MAX_CONCURRENT_FILES.saturating_sub(running);
            let mut started = Vec::new();
            for item in st.items.iter_mut() {
                if free == 0 {
                    break;
                }
                if item.state == UploadState::Queued && !item.running {
                    item.running = true;
                    item.state = UploadState::Uploading;
                    started.push(item.id);
                    free -= 1;
                }
            }
            started
        };
        if !started.is_empty() {
            self.emit();
        }
        for id in started {
            let queue = self.clone();
            thread::spawn(move || queue.run(id));
        }
    }

    fn job(&self, id: u64) -> Option<Job> {
        self.with_item(id, |i| Job {
            drive_id: i.drive_id.clone(),
            folder_id: i.folder_id.clone(),
            name: i.name.clone(),
            path: i.path.clone(),
            size: i.size,
            mtime: i.mtime,
            file_id: i.file_id.clone(),
            part_bytes: i.part_bytes,
            total_parts: i.total_parts,
            done: i.done_parts.clone(),
            needs_status: i.needs_status,
        })
    }

    fn is_uploading(&self, id: u64) -> bool {
        self.with_item(id, |i| i.state == UploadState::Uploading)
            .unwrap_or(false)
    }

    /// The worker thread for one upload. Runs until the upload finishes, fails, waits for a name, is paused or is
    /// cancelled, then starts whatever is queued next.
    fn run(&self, id: u64) {
        let outcome = self.drive_upload(id);
        {
            let mut st = self.lock();
            if let Some(position) = st.items.iter().position(|i| i.id == id) {
                st.items[position].running = false;
                if let Some(state) = outcome {
                    st.items[position].state = state;
                }
                // A finished upload leaves the queue; the change notice reports it once.
                if st.items[position].state == UploadState::Done {
                    let finished = st.items.remove(position).public();
                    st.finished.push(finished);
                }
            }
        }
        self.emit();
        self.pump();
    }

    /// Sends one upload to the end. `None` means the upload was paused or cancelled and its state is left as it is.
    fn drive_upload(&self, id: u64) -> Option<UploadState> {
        let mut job = self.job(id)?;
        if file_stamp(&job.path) != Some((job.size, job.mtime)) {
            return Some(UploadState::Failed(
                "The file changed on disk after it was added.".to_owned(),
            ));
        }

        if job.file_id.is_none() {
            let created = match self.create(&job) {
                Ok(created) => created,
                Err(state) => return Some(state),
            };
            if !self.attach(id, &created) {
                // Cancelled while the create was in flight: nobody else knows the server-side upload exists.
                self.abort_remote(&job.drive_id, &created.file_id);
                return None;
            }
            job.file_id = Some(created.file_id);
            job.part_bytes = created.part_bytes;
            job.total_parts = created.total_parts;
        }
        let Some(file_id) = job.file_id.clone() else {
            return Some(UploadState::Failed(
                "The server did not create the file.".to_owned(),
            ));
        };

        if job.needs_status {
            let path = upload_path(&job.drive_id, &file_id);
            match self.call("GET", &path, None) {
                Ok(reply) => {
                    let received = received_parts(&reply, job.total_parts);
                    job.done = received.clone();
                    self.with_item(id, |i| {
                        i.bytes_sent = bytes_of(&received, i.size, i.part_bytes);
                        i.done_parts = received;
                        i.needs_status = false;
                    });
                }
                Err(e) => return Some(UploadState::Failed(e.message)),
            }
        }

        for n in 1..=job.total_parts {
            if job.done.contains(&n) {
                continue;
            }
            if !self.is_uploading(id) {
                return None;
            }
            let Some((offset, len)) = part_range(job.size, job.part_bytes, n) else {
                return Some(UploadState::Failed(
                    "The part sizes do not add up.".to_owned(),
                ));
            };
            let path = format!("{}/parts/{n}", upload_path(&job.drive_id, &file_id));
            if let Err(e) = self.put_part(&path, &job.path, offset, len) {
                return Some(UploadState::Failed(e.message));
            }
            job.done.insert(n);
            self.with_item(id, |i| {
                i.done_parts.insert(n);
                i.bytes_sent += len;
            });
            self.emit();
        }

        // Thumbnail and media details are made here, before `complete` needs them. Any failure leaves them out.
        let media = prepare_media(&job.path, &job.name);
        let mut meta = Map::new();
        if let Some(width) = media.width {
            meta.insert("width".to_owned(), json!(width));
        }
        if let Some(height) = media.height {
            meta.insert("height".to_owned(), json!(height));
        }
        if let Some(duration) = media.duration_ms {
            meta.insert("durationMs".to_owned(), json!(duration));
        }
        let complete = format!("{}/complete", upload_path(&job.drive_id, &file_id));
        if let Err(e) = self.call("POST", &complete, Some(Value::Object(meta))) {
            return Some(UploadState::Failed(e.message));
        }
        // The thumbnail is a nicety: a refused PUT does not fail the upload, but it is logged and the item carries a
        // warning into the finished report.
        match media.thumb {
            Some(thumb) => {
                let path = format!(
                    "/drives/{}/files/{}/thumb",
                    enc(&job.drive_id),
                    enc(&file_id)
                );
                if let Err(e) = self.put(&path, thumb) {
                    eprintln!(
                        "drive upload: the thumbnail of {} was not stored: {}",
                        job.name, e.message
                    );
                    self.with_item(id, |i| {
                        i.thumb_warning =
                            Some(format!("The thumbnail was not stored: {}", e.message));
                    });
                }
            }
            None => {
                if IMAGE_EXTS.contains(&extension(&job.name).as_str()) {
                    eprintln!("drive upload: no thumbnail could be made of {}", job.name);
                    self.with_item(id, |i| {
                        i.thumb_warning = Some("No thumbnail could be made.".to_owned());
                    });
                }
            }
        }
        self.forget(&file_id);
        Some(UploadState::Done)
    }

    /// The server's create for an upload that has no file yet.
    fn create(&self, job: &Job) -> Result<CreatedUpload, UploadState> {
        let body = json!({
            "folder": job.folder_id,
            "name": job.name,
            "size": job.size,
            "mime": mime_for(&job.name),
        });
        let path = format!("/drives/{}/uploads", enc(&job.drive_id));
        let reply = self.call("POST", &path, Some(body)).map_err(|e| {
            if e.is_name_taken() {
                UploadState::NameConflict {
                    suggestion: e.suggestion,
                }
            } else {
                UploadState::Failed(e.message)
            }
        })?;
        let file_id = reply
            .pointer("/file/id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| UploadState::Failed("The server did not return the file.".to_owned()))?;
        let part_bytes = reply
            .get("partBytes")
            .and_then(Value::as_u64)
            .filter(|&p| p > 0)
            .unwrap_or(FALLBACK_PART_BYTES);
        let total_parts = reply
            .get("totalParts")
            .and_then(Value::as_u64)
            .and_then(|t| u32::try_from(t).ok())
            .filter(|&t| t > 0)
            .unwrap_or_else(|| total_parts_for(job.size, part_bytes));
        Ok(CreatedUpload {
            file_id,
            part_bytes,
            total_parts,
        })
    }

    /// Stores the server's file id and writes the resume record. False when the item has been removed meanwhile.
    fn attach(&self, id: u64, created: &CreatedUpload) -> bool {
        let record = self.with_item(id, |item| {
            item.file_id = Some(created.file_id.clone());
            item.part_bytes = created.part_bytes;
            item.total_parts = created.total_parts;
            PendingUpload {
                drive_id: item.drive_id.clone(),
                file_id: created.file_id.clone(),
                path: item.path.clone(),
                size: item.size,
                mtime: item.mtime,
                part_bytes: created.part_bytes,
                total_parts: created.total_parts,
            }
        });
        match record {
            Some(record) => {
                self.persist(&record);
                true
            }
            None => false,
        }
    }

    /// One part, with retries and backoff. The bytes are read again for each attempt, so a 50 MiB part is not kept
    /// around between attempts.
    fn put_part(&self, path: &str, source: &Path, offset: u64, len: u64) -> Result<(), DriveError> {
        let mut attempt: u32 = 0;
        loop {
            let bytes = read_part(source, offset, len).map_err(|e| {
                DriveError::new(None, None, format!("Could not read the file: {e}"))
            })?;
            match self.put(path, bytes) {
                Ok(_) => return Ok(()),
                Err(e) if attempt < PART_RETRIES && retryable(&e) => {
                    thread::sleep(self.inner.backoff * 2u32.pow(attempt));
                    attempt += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn abort_remote(&self, drive_id: &str, file_id: &str) {
        let _ = self.call("DELETE", &upload_path(drive_id, file_id), None);
        self.forget(file_id);
    }

    fn load_pending(&self) {
        let Ok(entries) = fs::read_dir(&self.inner.state_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let record_path = entry.path();
            if record_path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&record_path) else {
                continue;
            };
            let Ok(pending) = serde_json::from_str::<PendingUpload>(&text) else {
                // An unreadable record cannot be resumed; drop it.
                let _ = fs::remove_file(&record_path);
                continue;
            };
            if file_stamp(&pending.path) != Some((pending.size, pending.mtime)) {
                // The local file changed since the upload began: abandon the server side too.
                let _ = self.call(
                    "DELETE",
                    &upload_path(&pending.drive_id, &pending.file_id),
                    None,
                );
                let _ = fs::remove_file(&record_path);
                continue;
            }
            self.adopt(pending);
        }
        self.pump();
    }

    /// Adds a resumed upload to the queue, unless it is already there.
    fn adopt(&self, pending: PendingUpload) {
        let name = pending
            .path
            .file_name()
            .map_or_else(|| "upload".to_owned(), |n| n.to_string_lossy().into_owned());
        let added = {
            let mut st = self.lock();
            let known = st
                .items
                .iter()
                .any(|i| i.file_id.as_deref() == Some(pending.file_id.as_str()));
            if known {
                false
            } else {
                st.next_id += 1;
                let id = st.next_id;
                st.items.push(Item {
                    id,
                    name,
                    drive_id: pending.drive_id,
                    folder_id: None,
                    path: pending.path,
                    size: pending.size,
                    mtime: pending.mtime,
                    file_id: Some(pending.file_id),
                    part_bytes: pending.part_bytes,
                    total_parts: pending.total_parts,
                    done_parts: BTreeSet::new(),
                    bytes_sent: 0,
                    state: UploadState::Queued,
                    running: false,
                    needs_status: true,
                    thumb_warning: None,
                });
                true
            }
        };
        if added {
            self.emit();
        }
    }

    // -----------------------------------------------------------------------------------------------------------------
    // Records and transport
    // -----------------------------------------------------------------------------------------------------------------

    fn state_path(&self, file_id: &str) -> PathBuf {
        let safe: String = file_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        self.inner.state_dir.join(format!("{safe}.json"))
    }

    fn persist(&self, record: &PendingUpload) {
        let _ = fs::create_dir_all(&self.inner.state_dir);
        if let Ok(text) = serde_json::to_string_pretty(record) {
            let _ = fs::write(self.state_path(&record.file_id), text);
        }
    }

    fn forget(&self, file_id: &str) {
        let _ = fs::remove_file(self.state_path(file_id));
    }

    /// A JSON request, waiting for the transport's reply on this thread.
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, DriveError> {
        let (tx, rx) = mpsc::channel::<Result<Value, DriveError>>();
        self.inner.transport.request(
            method,
            path,
            body,
            Box::new(move |reply: Result<Value, DriveError>| {
                let _ = tx.send(reply);
            }),
        );
        rx.recv().unwrap_or_else(|_| {
            Err(DriveError::new(
                None,
                None,
                "The transport dropped the request.",
            ))
        })
    }

    /// A raw PUT, waiting for the transport's reply on this thread.
    fn put(&self, path: &str, bytes: Vec<u8>) -> Result<Value, DriveError> {
        let (tx, rx) = mpsc::channel::<Result<Value, DriveError>>();
        self.inner.transport.put_bytes(
            path,
            bytes,
            Box::new(move |reply: Result<Value, DriveError>| {
                let _ = tx.send(reply);
            }),
        );
        rx.recv().unwrap_or_else(|_| {
            Err(DriveError::new(
                None,
                None,
                "The transport dropped the request.",
            ))
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Pure helpers
// ---------------------------------------------------------------------------------------------------------------------

fn upload_path(drive_id: &str, file_id: &str) -> String {
    format!("/drives/{}/uploads/{}", enc(drive_id), enc(file_id))
}

/// How many parts a file of `size` bytes takes at `part_bytes` per part. An empty file is one (empty) part.
pub fn total_parts_for(size: u64, part_bytes: u64) -> u32 {
    if part_bytes == 0 {
        return 0;
    }
    let parts = size.div_ceil(part_bytes).max(1);
    u32::try_from(parts).unwrap_or(u32::MAX)
}

/// The byte offset and length of part `n` (1-based), or `None` when `n` is out of range.
pub fn part_range(size: u64, part_bytes: u64, n: u32) -> Option<(u64, u64)> {
    if part_bytes == 0 || n == 0 {
        return None;
    }
    let offset = u64::from(n - 1).checked_mul(part_bytes)?;
    if offset > size || (offset == size && size > 0) {
        return None;
    }
    Some((offset, (size - offset).min(part_bytes)))
}

/// The parts the server reports as received, kept to the range `1..=total`.
fn received_parts(reply: &Value, total: u32) -> BTreeSet<u32> {
    reply
        .get("receivedParts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter_map(|n| u32::try_from(n).ok())
        .filter(|n| (1..=total).contains(n))
        .collect()
}

/// The bytes covered by the parts in `parts`.
fn bytes_of(parts: &BTreeSet<u32>, size: u64, part_bytes: u64) -> u64 {
    parts
        .iter()
        .filter_map(|&n| part_range(size, part_bytes, n))
        .map(|(_, len)| len)
        .sum()
}

/// A 4xx reply will not change on retry, except a timeout or a rate limit. Transport failures and 5xx are retried.
fn retryable(e: &DriveError) -> bool {
    match e.status {
        Some(status) if (400..500).contains(&status) => status == 408 || status == 429,
        _ => true,
    }
}

/// Reads `len` bytes at `offset`.
fn read_part(path: &Path, offset: u64, len: u64) -> std::io::Result<Vec<u8>> {
    let len = usize::try_from(len)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// The file's size and modification time in milliseconds since the Unix epoch. `None` when it is not a readable file.
fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let millis = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis();
    Some((meta.len(), u64::try_from(millis).ok()?))
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// The mime type sent on create, by extension.
pub fn mime_for(name: &str) -> &'static str {
    match extension(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "heic" | "heif" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Thumbnails and media details
// ---------------------------------------------------------------------------------------------------------------------

/// What can be made from a file for the server: a WebP thumbnail, and the dimensions and length when there are any.
#[derive(Default)]
struct Media {
    thumb: Option<Vec<u8>>,
    width: Option<u64>,
    height: Option<u64>,
    duration_ms: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Image,
    Video,
    Audio,
    Other,
}

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "gif", "bmp", "webp", "ico", "svg", "heic", "heif", "avif",
];
const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi"];
const AUDIO_EXTS: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus"];

/// Makes the thumbnail and media details for the file. Any failure, including a panic in a decoder, gives an empty
/// result: the upload itself never depends on it.
fn prepare_media(path: &Path, name: &str) -> Media {
    let ext = extension(name);
    let kind = if IMAGE_EXTS.contains(&ext.as_str()) {
        Kind::Image
    } else if VIDEO_EXTS.contains(&ext.as_str()) {
        Kind::Video
    } else if AUDIO_EXTS.contains(&ext.as_str()) {
        Kind::Audio
    } else {
        Kind::Other
    };
    panic::catch_unwind(AssertUnwindSafe(|| match kind {
        Kind::Image => image_media(path),
        Kind::Video => video_media(path),
        Kind::Audio => audio_media(path),
        Kind::Other => Media::default(),
    }))
    .unwrap_or_default()
}

fn webp(picture: &Picture) -> Option<Vec<u8>> {
    rimelight_picture::encode(picture, "webp").ok()
}

/// The WebP thumbnail of an image file, the same one an upload stores. None when the file does not decode. Used by the
/// backfill for files uploaded without one. A panic in a decoder gives None.
pub(crate) fn thumb_of_image(path: &Path) -> Option<Vec<u8>> {
    panic::catch_unwind(AssertUnwindSafe(|| {
        rimelight_picture::load(path)
            .ok()
            .and_then(|picture| webp(&picture.thumbnail(THUMB_SIDE)))
    }))
    .ok()
    .flatten()
}

fn image_media(path: &Path) -> Media {
    let Ok(picture) = rimelight_picture::load(path) else {
        return Media::default();
    };
    let (width, height) = (picture.w, picture.h);
    let thumb = webp(&picture.thumbnail(THUMB_SIDE));
    Media {
        thumb,
        width: Some(u64::from(width)),
        height: Some(u64::from(height)),
        duration_ms: None,
    }
}

fn video_media(path: &Path) -> Media {
    let info = rimelight_media::probe_media(path).ok();
    let thumb = rimelight_media::poster(path, POSTER_FRACTION, THUMB_SIDE)
        .ok()
        .and_then(|poster| {
            webp(&Picture {
                w: poster.width,
                h: poster.height,
                rgba: poster.bytes().to_vec(),
            })
        });
    Media {
        thumb,
        width: info.as_ref().map(|i| u64::from(i.width)),
        height: info.as_ref().map(|i| u64::from(i.height)),
        duration_ms: info.map(|i| i.duration_ms),
    }
}

fn audio_media(path: &Path) -> Media {
    rimelight_media::probe_media(path)
        .ok()
        .map(|info| Media {
            duration_ms: Some(info.duration_ms),
            ..Media::default()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::time::SystemTime;

    /// A fake server. Answers are keyed by `"METHOD path"`: each is used once, except the last, which repeats. A key
    /// with no answer gets `{}`. Every request and every part is recorded.
    #[derive(Default)]
    struct Fake {
        answers: Mutex<HashMap<String, VecDeque<Result<Value, DriveError>>>>,
        requests: Mutex<Vec<(String, String, Option<Value>)>>,
        puts: Mutex<Vec<(String, Vec<u8>)>>,
    }

    impl Fake {
        fn answer(&self, key: &str, answers: Vec<Result<Value, DriveError>>) {
            self.answers
                .lock()
                .unwrap()
                .insert(key.to_owned(), answers.into());
        }

        fn reply(&self, key: &str) -> Result<Value, DriveError> {
            let mut answers = self.answers.lock().unwrap();
            match answers.get_mut(key) {
                Some(queue) if queue.len() > 1 => queue.pop_front().unwrap(),
                Some(queue) if queue.len() == 1 => queue.front().unwrap().clone(),
                _ => Ok(json!({})),
            }
        }

        /// The bodies of the requests with `method` and `path`, in order.
        fn bodies(&self, method: &str, path: &str) -> Vec<Value> {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, p, _)| m == method && p == path)
                .filter_map(|(_, _, b)| b.clone())
                .collect()
        }

        fn sent(&self, method: &str, path: &str) -> usize {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, p, _)| m == method && p == path)
                .count()
        }

        fn put_paths(&self) -> Vec<String> {
            self.puts
                .lock()
                .unwrap()
                .iter()
                .map(|(p, _)| p.clone())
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
            self.requests
                .lock()
                .unwrap()
                .push((method.to_owned(), path.to_owned(), body));
            reply(self.reply(&format!("{method} {path}")));
        }

        fn put_bytes(
            &self,
            path: &str,
            bytes: Vec<u8>,
            reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
        ) {
            self.puts.lock().unwrap().push((path.to_owned(), bytes));
            reply(self.reply(&format!("PUT {path}")));
        }

        fn content_url(&self, path: &str) -> String {
            format!("https://drive.test{path}")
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
                "downloads are not faked here",
            )));
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "drive-ui-upload-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    fn queue(fake: &Arc<Fake>, state_dir: &Path) -> UploadQueue {
        UploadQueue::build(
            fake.clone(),
            state_dir.to_path_buf(),
            Arc::new(|_view: UploadView| {}),
            Duration::ZERO,
        )
    }

    /// The server's create reply (201) for a multipart upload: the pending file row, the upload id (null for a
    /// single-part file), the part size and the part count.
    fn created(file_id: &str, part_bytes: u64, total_parts: u32) -> Value {
        let upload_id = if total_parts > 1 {
            json!("u1")
        } else {
            Value::Null
        };
        json!({
            "file": {
                "id": file_id,
                "folderId": null,
                "name": "a.txt",
                "mime": "text/plain",
                "size": 5,
                "hasThumb": false,
                "width": null,
                "height": null,
                "durationMs": null,
                "public": false,
                "createdAt": 1.0,
                "createdBy": "me",
                "updatedAt": 1.0,
                "trashedAt": null,
                "trashedBy": null,
                "uploadState": "pending"
            },
            "uploadId": upload_id,
            "partBytes": part_bytes,
            "totalParts": total_parts,
        })
    }

    fn state_of(q: &UploadQueue, id: u64) -> Option<UploadState> {
        q.view()
            .items
            .iter()
            .find(|i| i.id == id)
            .map(|i| i.state.clone())
    }

    /// Polls until `check` holds for the view, or fails the test.
    fn wait_view(q: &UploadQueue, check: impl Fn(&UploadView) -> bool) {
        for _ in 0..2000 {
            if check(&q.view()) {
                return;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out; view was {:?}", q.view());
    }

    /// Waits until upload `id` has finished: it has left the queue.
    fn wait_done(q: &UploadQueue, id: u64) {
        wait_view(q, |v| !v.items.iter().any(|i| i.id == id));
    }

    #[test]
    fn chunking_covers_the_file_exactly() {
        let mib = 1024 * 1024u64;
        let size = 5 * 1024 * mib; // 5 GiB
        assert_eq!(total_parts_for(size, 50 * mib), 103);
        assert_eq!(part_range(size, 50 * mib, 1), Some((0, 50 * mib)));
        assert_eq!(
            part_range(size, 50 * mib, 103),
            Some((102 * 50 * mib, 20 * mib))
        );
        assert_eq!(part_range(size, 50 * mib, 104), None);

        assert_eq!(total_parts_for(10, 4), 3);
        assert_eq!(part_range(10, 4, 1), Some((0, 4)));
        assert_eq!(part_range(10, 4, 3), Some((8, 2)));
        assert_eq!(part_range(10, 4, 4), None);
        let covered: u64 = (1..=total_parts_for(10, 4))
            .map(|n| part_range(10, 4, n).unwrap().1)
            .sum();
        assert_eq!(covered, 10);

        assert_eq!(total_parts_for(0, 4), 1);
        assert_eq!(part_range(0, 4, 1), Some((0, 0)));
        assert_eq!(part_range(0, 4, 2), None);
    }

    #[test]
    fn read_part_seeks_to_the_offset() {
        let dir = temp_dir("read");
        let file = write_file(&dir, "digits.bin", b"0123456789");
        assert_eq!(read_part(&file, 4, 4).unwrap(), b"4567".to_vec());
        assert!(read_part(&file, 8, 4).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_sends_only_the_missing_parts() {
        let dir = temp_dir("resume");
        let state = dir.join("state");
        fs::create_dir_all(&state).unwrap();
        let file = write_file(&dir, "clip.bin", b"0123456789");
        let (size, mtime) = file_stamp(&file).unwrap();
        let record = PendingUpload {
            drive_id: "drive1".to_owned(),
            file_id: "f1".to_owned(),
            path: file.clone(),
            size,
            mtime,
            part_bytes: 4,
            total_parts: 3,
        };
        fs::write(
            state.join("f1.json"),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();

        let fake = Arc::new(Fake::default());
        fake.answer(
            "GET /drives/drive1/uploads/f1",
            vec![Ok(json!({"receivedParts": [1, 3], "totalParts": 3}))],
        );
        let q = queue(&fake, &state);
        q.resume_pending();
        // The complete call is the last request; the upload leaves the queue right after it.
        wait_view(&q, |v| {
            v.items.is_empty() && fake.sent("POST", "/drives/drive1/uploads/f1/complete") == 1
        });

        assert_eq!(
            fake.put_paths(),
            vec!["/drives/drive1/uploads/f1/parts/2".to_owned()]
        );
        assert_eq!(fake.puts.lock().unwrap()[0].1, b"4567".to_vec());
        assert!(!state.join("f1.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_changed_file_is_aborted_and_dropped_on_resume() {
        let dir = temp_dir("changed");
        let state = dir.join("state");
        fs::create_dir_all(&state).unwrap();
        let file = write_file(&dir, "clip.bin", b"0123456789");
        let (size, mtime) = file_stamp(&file).unwrap();
        let record = PendingUpload {
            drive_id: "drive1".to_owned(),
            file_id: "f1".to_owned(),
            path: file.clone(),
            size,
            mtime: mtime + 1,
            part_bytes: 4,
            total_parts: 3,
        };
        fs::write(
            state.join("f1.json"),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();

        let fake = Arc::new(Fake::default());
        let q = queue(&fake, &state);
        q.resume_pending();
        for _ in 0..2000 {
            if !state.join("f1.json").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }

        assert!(!state.join("f1.json").exists());
        assert_eq!(fake.sent("DELETE", "/drives/drive1/uploads/f1"), 1);
        assert!(q.view().items.is_empty());
        assert!(fake.put_paths().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn name_taken_waits_for_a_name_then_creates_the_file() {
        let dir = temp_dir("conflict");
        let state = dir.join("state");
        let file = write_file(&dir, "a.txt", b"hello");

        let fake = Arc::new(Fake::default());
        fake.answer(
            "POST /drives/drive1/uploads",
            vec![
                Err(DriveError::from_body(
                    Some(409),
                    &json!({"error": "name_taken", "suggestion": "a (2).txt"}),
                    "taken",
                )),
                Ok(created("f1", 4, 2)),
            ],
        );
        let q = queue(&fake, &state);
        let id = q.enqueue("drive1", None, file);

        wait_view(&q, |v| {
            v.items.iter().any(|i| {
                i.id == id
                    && i.state
                        == UploadState::NameConflict {
                            suggestion: Some("a (2).txt".to_owned()),
                        }
            })
        });
        q.accept_suggestion(id);
        wait_done(&q, id);

        let names: Vec<String> = fake
            .bodies("POST", "/drives/drive1/uploads")
            .iter()
            .filter_map(|b| b["name"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(names, vec!["a.txt".to_owned(), "a (2).txt".to_owned()]);
        assert_eq!(fake.put_paths().len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_and_retry_uses_the_new_name() {
        let dir = temp_dir("rename");
        let state = dir.join("state");
        let file = write_file(&dir, "a.txt", b"hello");

        let fake = Arc::new(Fake::default());
        fake.answer(
            "POST /drives/drive1/uploads",
            vec![
                Err(DriveError::from_body(
                    Some(409),
                    &json!({"error": "name_taken"}),
                    "taken",
                )),
                Ok(created("f1", 4, 2)),
            ],
        );
        let q = queue(&fake, &state);
        let id = q.enqueue("drive1", Some("folder9".to_owned()), file);

        wait_view(&q, |v| {
            v.items
                .iter()
                .any(|i| i.id == id && matches!(i.state, UploadState::NameConflict { .. }))
        });
        q.rename_and_retry(id, "renamed.txt");
        wait_done(&q, id);

        let bodies = fake.bodies("POST", "/drives/drive1/uploads");
        assert_eq!(bodies[1]["name"], "renamed.txt");
        assert_eq!(bodies[1]["folder"], "folder9");
        assert_eq!(state_of(&q, id), None, "a finished upload leaves the queue");
        let _ = fs::remove_dir_all(&dir);
    }
}
