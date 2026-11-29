//! The Mail page controller: plain Rust with no Slint.
//!
//! The wire types and paths follow `packages/mail` (the server routes in `src/api/index.ts`, the shapes in
//! `src/types.ts`). Personal mounts that API at `/api/mail`; the registry routes (`/registry`) are personal-only.
//!
//! Threading: a [`MailTransport`] may answer on another thread or synchronously inside `request`. The state lock is
//! never held across a transport call, an `on_notify` call or an `on_change` call, so a synchronous reply can re-enter
//! the controller. Every load carries a generation number, and a reply for an inbox, folder, search, thread or compose
//! session the user has left is ignored. The `new_id` and `now_ms` callbacks run under the lock, so they must not call
//! back into the controller.
//!
//! Every app maps [`MailView`] onto its own generated Slint types. This crate never names a Slint type.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod preview;

/// The page's Slint markup, for an app's build script to register as the library path `mail_ui`.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// The message shown when the server has no mail routes (404 or 501 from `GET /inboxes`).
pub const NOT_SET_UP: &str = "Mail isn't set up on this server yet.";

/// Raw attachment bytes per message, before base64. This is the server's limit (MAX_ATTACHMENT_BYTES in packages/mail
/// types). Base64 adds about 37%, so the encoded total stays under Cloudflare's 25 MB.
pub const MAX_ATTACHMENT_BYTES: u64 = 18 * 1024 * 1024;

/// Cloudflare Email Sending limits, as packages/mail types set them.
const MAX_RECIPIENTS: usize = 50;
const MAX_SUBJECT_CHARS: usize = 998;
const MAX_ATTACHMENTS: usize = 32;

const SEND_NEEDS_PAID: &str = "Sending needs the Workers Paid plan on Cloudflare.";

/// Threads per page (`limit` on `GET /inboxes/:id/threads`). The server caps `limit` at 200.
const THREAD_PAGE: usize = 50;

/// How many message ids the duplicate filter remembers.
const SEEN_LIMIT: usize = 500;

// ---------------------------------------------------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------------------------------------------------

/// Gets a downloaded file's name and bytes, or the error.
pub type DownloadDone = Box<dyn FnOnce(Result<(String, Vec<u8>), MailError>) + Send>;

/// The app's authenticated HTTP client. Paths are relative to the mail API root, for example `/inboxes`.
///
/// Each `done` is called exactly once. It may be called before the method returns.
pub trait MailTransport: Send + Sync {
    /// A JSON request. `body` is sent as JSON when it is `Some`.
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
        done: Box<dyn FnOnce(Result<serde_json::Value, MailError>) + Send>,
    );

    /// A multipart `POST` of one file to `path` (`/inboxes/:id/attachments`). The field name is `file`, as the server
    /// reads it. The reply is the stored `AttachmentMeta` as JSON.
    fn upload(
        &self,
        path: &str,
        filename: &str,
        mime: &str,
        bytes: Vec<u8>,
        done: Box<dyn FnOnce(Result<serde_json::Value, MailError>) + Send>,
    );

    /// A binary `GET` of `path`, such as an attachment download. The reply is the raw bytes.
    fn download(&self, path: &str, done: Box<dyn FnOnce(Result<Vec<u8>, MailError>) + Send>);
}

/// A failed request.
///
/// `status` is the HTTP status, or `None` when no response arrived or it did not parse. `code` is the server's
/// machine-readable error (the `error` field of its JSON body, such as `"sending_unavailable"`). The transport fills
/// it in. `message` is text for the user.
#[derive(Debug, Clone, PartialEq)]
pub struct MailError {
    pub status: Option<u16>,
    pub code: Option<String>,
    pub message: String,
    /// The server's parsed JSON error body, when the transport has it. The send path reads `failed[].error` here.
    /// Set it with [`MailError::with_details`].
    pub details: Option<Box<serde_json::Value>>,
}

impl MailError {
    pub fn new(status: Option<u16>, code: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.map(str::to_owned),
            message: message.into(),
            details: None,
        }
    }

    /// The same error with the server's parsed JSON body attached.
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(Box::new(details));
        self
    }
}

/// A new message, for the app's notification. `sender` is the display name, or the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailNotification {
    pub inbox_id: String,
    pub thread_id: String,
    pub sender: String,
    pub subject: String,
}

// ---------------------------------------------------------------------------------------------------------------------
// Wire types (camelCase, as `packages/mail/src/types.ts` defines them)
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub address: String,
}

/// `SystemFolder` in `types.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SystemFolder {
    Inbox,
    Sent,
    Drafts,
    Scheduled,
    Archive,
    Spam,
    Trash,
}

impl SystemFolder {
    /// The folders in the order the sidebar shows them.
    pub const ALL: [SystemFolder; 7] = [
        SystemFolder::Inbox,
        SystemFolder::Sent,
        SystemFolder::Drafts,
        SystemFolder::Scheduled,
        SystemFolder::Archive,
        SystemFolder::Spam,
        SystemFolder::Trash,
    ];

    /// The value the API uses for the folder (`folder=` on threads, and in patches).
    pub fn id(self) -> &'static str {
        match self {
            SystemFolder::Inbox => "inbox",
            SystemFolder::Sent => "sent",
            SystemFolder::Drafts => "drafts",
            SystemFolder::Scheduled => "scheduled",
            SystemFolder::Archive => "archive",
            SystemFolder::Spam => "spam",
            SystemFolder::Trash => "trash",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SystemFolder::Inbox => "Inbox",
            SystemFolder::Sent => "Sent",
            SystemFolder::Drafts => "Drafts",
            SystemFolder::Scheduled => "Scheduled",
            SystemFolder::Archive => "Archive",
            SystemFolder::Spam => "Spam",
            SystemFolder::Trash => "Trash",
        }
    }

    /// A generic icon name for the app to map onto its own icon set.
    pub fn icon(self) -> &'static str {
        match self {
            SystemFolder::Inbox => "inbox",
            SystemFolder::Sent => "send",
            SystemFolder::Drafts => "draft",
            SystemFolder::Scheduled => "schedule",
            SystemFolder::Archive => "archive",
            SystemFolder::Spam => "report",
            SystemFolder::Trash => "trash",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        SystemFolder::ALL.into_iter().find(|f| f.id() == id)
    }
}

/// `AttachmentMeta` in `types.ts`. `size` is in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMeta {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_id: Option<String>,
    pub r2_key: String,
}

/// `StoredMessage` in `types.ts`, with the fields this crate reads. `date` is epoch milliseconds (`Date.now()`).
/// `id` is the message's primary key (what `?msg=` and `ids` take). `message_id` is the RFC 5322 Message-ID.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMessage {
    pub id: String,
    pub thread_id: String,
    pub message_id: String,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Vec<String>,
    pub from: Address,
    #[serde(default)]
    pub to: Vec<Address>,
    #[serde(default)]
    pub cc: Vec<Address>,
    #[serde(default)]
    pub bcc: Vec<Address>,
    #[serde(default)]
    pub reply_to: Option<Vec<Address>>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub text_body: Option<String>,
    #[serde(default)]
    pub html_body: Option<String>,
    pub date: f64,
    pub read: bool,
    pub starred: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    /// The message has a text/calendar part.
    #[serde(default)]
    pub calendar: bool,
    /// Envelope recipients this inbound message was delivered to, lower-cased. Unset for sent mail.
    #[serde(default)]
    pub delivered_to: Vec<String>,
    /// Partly processed mail: "pending" or "failed". Unset for finished mail.
    #[serde(default)]
    pub processing: Option<String>,
    #[serde(default)]
    pub attachments: Vec<AttachmentMeta>,
}

/// `ThreadSummary` in `types.ts`. `lastDate` is epoch milliseconds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub thread_id: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub participants: Vec<Address>,
    pub last_date: f64,
    pub count: u32,
    pub unread: u32,
    #[serde(default)]
    pub snippet: String,
}

/// One row of `GET /inboxes`: `{ id, address, kind }`. `kind` is `"named"` or `"catchall"` on the personal server.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct InboxSummary {
    pub id: String,
    pub address: Address,
    pub kind: String,
    /// Every address the inbox may send as. Empty when the server lists none, in which case `address` is used.
    #[serde(default, rename = "sendAs")]
    pub send_as: Vec<Address>,
}

/// `Draft` in `types.ts`, as `GET /inboxes/:id/drafts` returns it (`{ drafts }`, newest updated first).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DraftRecord {
    id: String,
    from: Address,
    #[serde(default)]
    to: Vec<Address>,
    #[serde(default)]
    cc: Vec<Address>,
    #[serde(default)]
    bcc: Vec<Address>,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    html_body: String,
    #[serde(default)]
    text_body: String,
    #[serde(default)]
    in_reply_to: Option<String>,
    #[serde(default)]
    references: Vec<String>,
    #[serde(default)]
    attachments: Vec<AttachmentMeta>,
    #[serde(default)]
    scheduled_at: Option<f64>,
    #[serde(default)]
    send_error: Option<String>,
    updated_at: f64,
}

/// A label from `GET /inboxes/:id/labels`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct LabelRecord {
    name: String,
    color: String,
}

#[derive(Deserialize)]
struct InboxesResponse {
    inboxes: Vec<InboxSummary>,
}

#[derive(Deserialize)]
struct ThreadsResponse {
    threads: Vec<ThreadSummary>,
}

/// `{ messages }`, from both the thread route and search.
#[derive(Deserialize)]
struct MessagesResponse {
    messages: Vec<StoredMessage>,
}

#[derive(Deserialize)]
struct DraftsResponse {
    drafts: Vec<DraftRecord>,
}

#[derive(Deserialize)]
struct CapabilitiesResponse {
    sending: bool,
}

#[derive(Deserialize)]
struct SignatureRecord {
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct SignatureResponse {
    signature: SignatureRecord,
}

#[derive(Deserialize)]
struct LabelsResponse {
    labels: Vec<LabelRecord>,
}

#[derive(Deserialize)]
struct BlocksResponse {
    patterns: Vec<String>,
}

/// A `MailEvent` from `types.ts`, as the live socket sends it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum WireEvent {
    #[serde(rename_all = "camelCase")]
    Message {
        inbox_id: String,
        thread_id: String,
        message_id: String,
        subject: String,
        from: Address,
    },
    #[serde(rename_all = "camelCase")]
    Changed { inbox_id: String },
}

/// Body for `POST /inboxes/:id/send` and `PUT /inboxes/:id/drafts/:draftId`. `scheduledAt` is only sent with a draft.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageBody {
    from: Address,
    to: Vec<Address>,
    cc: Vec<Address>,
    bcc: Vec<Address>,
    subject: String,
    html_body: String,
    text_body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_reply_to: Option<String>,
    references: Vec<String>,
    attachments: Vec<AttachmentMeta>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scheduled_at: Option<f64>,
}

/// The `patch` of `PATCH /inboxes/:id/messages`. Only the fields set are sent.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
struct MessagePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    read: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    starred: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    add_labels: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remove_labels: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct PatchBody {
    ids: Vec<String>,
    patch: MessagePatch,
}

// ---------------------------------------------------------------------------------------------------------------------
// View structs (snake_case mirrors of the Slint structs each app maps onto)
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailInboxRow {
    pub id: String,
    /// The display name, or the address when there is none.
    pub name: String,
    pub address: String,
    pub kind: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailFolderRow {
    /// The API folder id, such as `"inbox"`.
    pub id: String,
    pub label: String,
    pub icon: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailThreadRow {
    /// The thread id. In Drafts and Scheduled it is the draft id.
    pub id: String,
    pub sender: String,
    pub subject: String,
    pub snippet: String,
    /// Formatted as `YYYY-MM-DD HH:MM` in UTC. The crate has no local clock on wasm.
    pub date: String,
    pub unread: bool,
    pub count: u32,
    pub selected: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailAttachmentRow {
    pub id: String,
    /// The message's primary key, which the download route takes as `?msg=`. Empty for compose attachments.
    pub message_id: String,
    pub name: String,
    /// Formatted, such as `"12 KB"`.
    pub size: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailMessageRow {
    pub id: String,
    pub sender: String,
    pub address: String,
    /// The `to` names or addresses, joined with ", ".
    pub recipients: String,
    /// Formatted as `YYYY-MM-DD HH:MM` in UTC.
    pub date: String,
    /// The text body, or the HTML body reduced to plain text.
    pub body: String,
    pub starred: bool,
    pub attachments: Vec<MailAttachmentRow>,
    /// The envelope recipients this inbound message was delivered to.
    pub delivered_to: Vec<String>,
    /// True when the server could not fully process the message. The server has no such marker yet, so this is false.
    pub incomplete: bool,
}

/// One From choice: an inbox and one address it may send as. `from_index` in [`MailComposeData`] indexes these.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailSenderRow {
    /// The inbox the send, and any saved draft, use.
    pub inbox_id: String,
    pub address: String,
    /// The display name, or the address when there is none.
    pub name: String,
}

/// A label of the selected inbox. `selected` means it filters the list. `applied` means every message of the open
/// conversation has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailLabelRow {
    pub name: String,
    pub color: String,
    pub selected: bool,
    pub applied: bool,
}

/// One contact row. `saved` is false for an address that is only suggested from mail.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailContactRow {
    pub address: String,
    pub name: String,
    pub saved: bool,
}

/// The invitation card in an open message. An empty `message_id` means there is no invitation. `status` is "",
/// "accepted", "tentative" or "declined": the reply the user has sent. `when` is the start, and the end after an
/// en dash. Times are formatted by the app, except all-day, floating and unresolved-zone values, which are shown as
/// the server gives them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailInviteData {
    pub message_id: String,
    pub title: String,
    pub when: String,
    pub location: String,
    pub description: String,
    pub organizer: String,
    pub attendees: String,
    pub recurrence: String,
    pub status: String,
    pub cancelled: bool,
    /// False when sending is off, the invitation is cancelled or a reply, or the inbox isn't invited.
    pub can_reply: bool,
    pub note: String,
    pub sending: bool,
}

/// The New event form. `start` and `end` are the text the app shows, in local time. The send takes the epoch
/// milliseconds that the app passes to `event_send`. `to` is a comma-separated list of invitees.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailEventDraft {
    pub title: String,
    pub start: String,
    pub end: String,
    pub location: String,
    pub description: String,
    pub to: String,
    pub error: String,
    pub sending: bool,
}

/// The compose dialog. `from_index` is the index into [`MailView::inboxes`]. `to`, `cc` and `bcc` are comma-separated
/// addresses, and a name may be given as `Name <address>`. `body` is Markdown: bold, italic, links (http, https and
/// mailto only) and lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailComposeData {
    pub from_index: i32,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub error: String,
    pub sending: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MailView {
    /// `"loading"`, `"ready"`, `"error"` or `"unavailable"`.
    pub state: String,
    pub error: String,
    pub notice: String,
    pub can_send: bool,
    pub can_create: bool,
    pub inboxes: Vec<MailInboxRow>,
    pub folders: Vec<MailFolderRow>,
    pub threads: Vec<MailThreadRow>,
    pub threads_loading: bool,
    /// True when `load_more` will fetch an older page. Only the thread lists page.
    pub has_more: bool,
    pub search: String,
    /// The open conversation's thread id, or `""` when none is open.
    pub thread_id: String,
    pub thread_subject: String,
    pub messages: Vec<MailMessageRow>,
    pub thread_loading: bool,
    pub compose_open: bool,
    pub compose: MailComposeData,
    /// Files attached to the open compose.
    pub compose_attachments: Vec<MailAttachmentRow>,
    /// True while a file is uploading. Sending waits for it.
    pub compose_uploading: bool,
    /// The From choices, flattened: each inbox's send-as addresses (or its own address). `from_index` indexes this.
    pub senders: Vec<MailSenderRow>,
    pub create_open: bool,
    pub create_address: String,
    pub create_name: String,
    pub create_error: String,
    pub creating: bool,
    pub confirm_delete_open: bool,
    pub settings_open: bool,
    pub settings_error: String,
    pub settings_saving: bool,
    /// The selected inbox's signature (plain text).
    pub signature_text: String,
    pub labels: Vec<MailLabelRow>,
    /// The selected inbox's blocked patterns.
    pub blocks: Vec<String>,
    /// Recipient suggestions for the field being edited. `suggestions_field` names that field.
    pub suggestions: Vec<MailContactRow>,
    pub suggestions_field: String,
    pub contacts_open: bool,
    pub contacts: Vec<MailContactRow>,
    pub contacts_search: String,
    pub contacts_error: String,
    /// The invitation card of the newest calendar message in the open conversation.
    pub invite: MailInviteData,
    pub event_open: bool,
    pub event: MailEventDraft,
    pub promote_open: bool,
    pub promote_address: String,
    pub promote_name: String,
    pub promote_error: String,
    pub promoting: bool,
}

// ---------------------------------------------------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------------------------------------------------

/// Threading headers for the message being composed, from the message replied to.
#[derive(Debug, Clone, PartialEq)]
struct ReplyContext {
    in_reply_to: Option<String>,
    references: Vec<String>,
}

/// One compose session. A new session starts with each compose, reply, forward or opened draft.
#[derive(Debug, Default)]
struct Session {
    /// Bumped whenever a session starts. Late upload results from an older session are dropped.
    generation: u64,
    /// The draft id for this session, from `new_id` on the first save, or the opened draft's id.
    draft_id: Option<String>,
    /// True once the draft has been saved on the server under `draft_id`.
    saved: bool,
    reply: Option<ReplyContext>,
    attachments: Vec<AttachmentMeta>,
    scheduled_at: Option<f64>,
    /// Uploads in flight.
    uploads: u32,
    /// Raw bytes of the uploads in flight.
    pending_bytes: u64,
    /// A save, schedule or send is in flight. Further ones are ignored.
    busy: bool,
    /// The inbox the saved copy of the draft lives in.
    draft_inbox: Option<String>,
    /// The inbox the attachments were uploaded to, or forwarded from. They can only be sent from it.
    att_inbox: Option<String>,
    /// The signature block inserted into the body, while the user has not edited it.
    sig_block: Option<String>,
    /// The From index the signature block belongs to.
    sig_from: i32,
}

/// Which list a thread-list reply fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    /// The first page of a folder, a label, or search results.
    Replace,
    /// An older page, appended to the list.
    Append,
}

struct State {
    view: MailView,
    inboxes: Vec<InboxSummary>,
    /// Index into `inboxes`. Only meaningful when `inboxes` is not empty.
    selected: usize,
    folder: SystemFolder,
    /// The label that filters the list. Its query ignores the folder.
    label_filter: Option<String>,
    /// Bumped by each inbox-list load.
    load_gen: u64,
    /// Bumped by each thread-list request (folder, search, label, inbox change, refresh, load more).
    list_gen: u64,
    /// Bumped whenever the open thread changes.
    thread_gen: u64,
    /// The open thread's messages, oldest first.
    thread: Vec<StoredMessage>,
    session: Session,
    /// The drafts of the current inbox, as last loaded.
    drafts: Vec<DraftRecord>,
    /// `lastDate` of the last thread on the loaded pages, when more may follow.
    next_before: Option<f64>,
    labels: Vec<LabelRecord>,
    blocks: Vec<String>,
    /// Signature text per inbox id.
    signatures: BTreeMap<String, String>,
    /// Message ids already notified, oldest first, bounded by `SEEN_LIMIT`.
    seen: Vec<String>,
    /// The From choices, flattened from `inboxes`.
    senders: Vec<SenderOption>,
    /// An old draft copy whose removal failed. Saves and sends wait until it is removed.
    stale: Option<(String, String)>,
    /// Bumped by each suggestion request. Older replies are ignored.
    suggest_gen: u64,
    /// Bumped by each contacts request.
    contacts_gen: u64,
    /// Bumped by each invitation request.
    invite_gen: u64,
    /// The last text typed into each recipient field, as (field, text). Suggestions are picked from it.
    typed: Option<(String, String)>,
    /// The inbox to select again after the inbox list reloads (set by a promote).
    reselect: Option<String>,
}

impl State {
    fn inbox_id(&self) -> Option<String> {
        self.inboxes.get(self.selected).map(|i| i.id.clone())
    }

    fn is_own(&self, address: &str) -> bool {
        self.inboxes
            .iter()
            .any(|i| i.address.address.eq_ignore_ascii_case(address))
    }
}

/// The Mail page state machine. Clone it freely: every clone shares the same state.
#[derive(Clone)]
pub struct MailController {
    transport: Arc<dyn MailTransport>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    on_notify: Arc<dyn Fn(MailNotification) + Send + Sync>,
    new_id: Arc<dyn Fn() -> String + Send + Sync>,
    now_ms: Arc<dyn Fn() -> f64 + Send + Sync>,
    format_time: Arc<dyn Fn(f64) -> String + Send + Sync>,
    state: Arc<Mutex<State>>,
}

impl MailController {
    /// `can_create` says whether the server has the personal registry (create and delete inboxes).
    /// `on_change` runs after every state change, on whichever thread made it.
    /// `on_notify` is called once for each new message event (duplicates are skipped).
    /// `new_id` returns a fresh unique id for a new draft (the apps pass a UUID generator).
    /// `now_ms` returns the current time in epoch milliseconds. Scheduling checks the time against it.
    pub fn new(
        transport: Arc<dyn MailTransport>,
        can_create: bool,
        on_change: Arc<dyn Fn() + Send + Sync>,
        on_notify: Arc<dyn Fn(MailNotification) + Send + Sync>,
        new_id: Arc<dyn Fn() -> String + Send + Sync>,
        now_ms: Arc<dyn Fn() -> f64 + Send + Sync>,
        format_time: Arc<dyn Fn(f64) -> String + Send + Sync>,
    ) -> Self {
        let state = State::blank(can_create);
        Self {
            transport,
            on_change,
            on_notify,
            new_id,
            now_ms,
            format_time,
            state: Arc::new(Mutex::new(state)),
        }
    }

    /// A snapshot of everything the page shows.
    pub fn view(&self) -> MailView {
        self.read(|s| s.view.clone())
    }

    // --- Plumbing -------------------------------------------------------------------------------------------------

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

    fn notice(&self, text: String) {
        self.update(|s| s.view.notice = text);
    }

    /// Sends a request. No lock is held here, so `handler` may run synchronously.
    fn send_request<F>(&self, method: &str, path: String, body: Option<Value>, handler: F)
    where
        F: FnOnce(&MailController, Result<Value, MailError>) + Send + 'static,
    {
        let me = self.clone();
        self.transport.request(
            method,
            &path,
            body,
            Box::new(move |result| handler(&me, result)),
        );
    }

    // --- Loading --------------------------------------------------------------------------------------------------

    /// Called when the page opens.
    pub fn opened(&self) {
        self.load();
    }

    /// Called from the retry button after an error or unavailable state.
    pub fn retry(&self) {
        self.update(|s| {
            s.view.state = "loading".to_owned();
            s.view.error.clear();
        });
        self.load();
    }

    /// Reloads the current list (the first page of the folder, label or search) without touching the open thread or
    /// the open compose. The apps call it to poll.
    pub fn refresh(&self) {
        self.load_threads();
    }

    /// Called when the live socket reconnects. Missed events are recovered by reloading the list.
    pub fn on_reconnected(&self) {
        self.refresh();
    }

    fn load(&self) {
        let generation = self.update(|s| {
            s.load_gen += 1;
            s.load_gen
        });
        self.send_request("GET", "/capabilities".to_owned(), None, |me, result| {
            let sending = result
                .ok()
                .and_then(|v| serde_json::from_value::<CapabilitiesResponse>(v).ok())
                .map(|c| c.sending)
                .unwrap_or(false);
            me.update(|s| s.view.can_send = sending);
        });
        self.send_request("GET", "/inboxes".to_owned(), None, move |me, result| {
            me.on_inboxes(generation, result);
        });
    }

    fn on_inboxes(&self, generation: u64, result: Result<Value, MailError>) {
        let parsed = result.and_then(parse::<InboxesResponse>);
        let loaded = self.update(|s| {
            if s.load_gen != generation {
                return None;
            }
            match parsed {
                Ok(response) => {
                    s.inboxes = response.inboxes;
                    if let Some(id) = s.reselect.take()
                        && let Some(index) = s.inboxes.iter().position(|i| i.id == id)
                    {
                        s.selected = index;
                    }
                    if s.selected >= s.inboxes.len() {
                        s.selected = 0;
                    }
                    s.view.state = "ready".to_owned();
                    s.view.error.clear();
                    refresh_rows(s);
                    Some(s.inboxes.iter().map(|i| i.id.clone()).collect::<Vec<_>>())
                }
                Err(e) => {
                    if matches!(e.status, Some(404) | Some(501)) {
                        s.view.state = "unavailable".to_owned();
                        s.view.error = NOT_SET_UP.to_owned();
                    } else {
                        s.view.state = "error".to_owned();
                        s.view.error = or_default_text(e.message, "Couldn't load your mail.");
                    }
                    None
                }
            }
        });
        let Some(inbox_ids) = loaded else {
            return;
        };
        for id in &inbox_ids {
            self.fetch_signature(id.clone());
        }
        if inbox_ids.is_empty() {
            self.update(|s| {
                s.view.threads.clear();
                s.view.threads_loading = false;
            });
        } else {
            self.fetch_labels(inbox_ids[0].clone());
            self.fetch_blocks(inbox_ids[0].clone());
            self.load_threads();
        }
    }

    /// Loads the first page of the list. A label filter, search or drafts folder each get their own query. The open
    /// thread and compose are left alone.
    fn load_threads(&self) {
        enum Query {
            Search(String),
            Drafts,
            Label(String),
            Folder(SystemFolder),
        }
        let target = self.update(|s| {
            s.list_gen += 1;
            s.next_before = None;
            let inbox = match s.inbox_id() {
                Some(id) => id,
                None => {
                    s.view.threads.clear();
                    s.view.threads_loading = false;
                    return None;
                }
            };
            s.view.threads_loading = true;
            let search = s.view.search.trim().to_owned();
            let query = if !search.is_empty() {
                Query::Search(search)
            } else if matches!(s.folder, SystemFolder::Drafts | SystemFolder::Scheduled) {
                Query::Drafts
            } else if let Some(label) = s.label_filter.clone() {
                Query::Label(label)
            } else {
                Query::Folder(s.folder)
            };
            Some((s.list_gen, inbox, query))
        });
        let Some((generation, inbox, query)) = target else {
            return;
        };
        match query {
            Query::Search(text) => {
                let path = format!("/inboxes/{}/search?q={}", enc(&inbox), enc(&text));
                self.send_request("GET", path, None, move |me, result| {
                    me.on_threads(generation, Page::Replace, true, result);
                });
            }
            Query::Drafts => {
                let folder = self.read(|s| s.folder);
                let path = format!("/inboxes/{}/drafts", enc(&inbox));
                self.send_request("GET", path, None, move |me, result| {
                    me.on_drafts(generation, folder, result);
                });
            }
            Query::Label(label) => {
                let path = format!(
                    "/inboxes/{}/threads?label={}&limit={THREAD_PAGE}",
                    enc(&inbox),
                    enc(&label)
                );
                self.send_request("GET", path, None, move |me, result| {
                    me.on_threads(generation, Page::Replace, false, result);
                });
            }
            Query::Folder(folder) => {
                let path = format!(
                    "/inboxes/{}/threads?folder={}&limit={THREAD_PAGE}",
                    enc(&inbox),
                    folder.id()
                );
                self.send_request("GET", path, None, move |me, result| {
                    me.on_threads(generation, Page::Replace, false, result);
                });
            }
        }
    }

    /// Fetches the next, older page of threads. Does nothing unless `view().has_more` is true.
    pub fn load_more(&self) {
        let target = self.update(|s| {
            let before = match s.next_before {
                Some(before) => before,
                None => return None,
            };
            let inbox = match s.inbox_id() {
                Some(id) => id,
                None => return None,
            };
            s.list_gen += 1;
            s.view.threads_loading = true;
            Some((s.list_gen, inbox, s.folder, s.label_filter.clone(), before))
        });
        let Some((generation, inbox, folder, label, before)) = target else {
            return;
        };
        let scope = match label {
            Some(label) => format!("label={}", enc(&label)),
            None => format!("folder={}", folder.id()),
        };
        let path = format!(
            "/inboxes/{}/threads?{scope}&limit={THREAD_PAGE}&before={}",
            enc(&inbox),
            before as i64
        );
        self.send_request("GET", path, None, move |me, result| {
            me.on_threads(generation, Page::Append, false, result);
        });
    }

    /// Fills the thread list from a page of `GET /threads`, or from search results (`searching`, messages).
    fn on_threads(
        &self,
        generation: u64,
        page: Page,
        searching: bool,
        result: Result<Value, MailError>,
    ) {
        let parsed: Result<(Vec<MailThreadRow>, Option<f64>), MailError> = if searching {
            result
                .and_then(parse::<MessagesResponse>)
                .map(|r| (threads_from_messages(&r.messages), None))
        } else {
            result.and_then(parse::<ThreadsResponse>).map(|r| {
                // The server returns newest first and pages on `lastDate`. A full page may have an older one after it.
                let next = if r.threads.len() >= THREAD_PAGE {
                    r.threads.last().map(|t| t.last_date)
                } else {
                    None
                };
                (r.threads.iter().map(thread_row).collect(), next)
            })
        };
        self.update(|s| {
            if s.list_gen != generation {
                return;
            }
            s.view.threads_loading = false;
            match parsed {
                Ok((rows, next)) => {
                    s.next_before = next;
                    match page {
                        Page::Replace => s.view.threads = rows,
                        Page::Append => {
                            for row in rows {
                                if !s.view.threads.iter().any(|t| t.id == row.id) {
                                    s.view.threads.push(row);
                                }
                            }
                        }
                    }
                    refresh_rows(s);
                }
                Err(e) => {
                    s.view.notice = or_default_text(e.message, "Couldn't load the conversations.");
                }
            }
        });
    }

    fn on_drafts(&self, generation: u64, folder: SystemFolder, result: Result<Value, MailError>) {
        let parsed = result.and_then(parse::<DraftsResponse>);
        self.update(|s| {
            if s.list_gen != generation {
                return;
            }
            s.view.threads_loading = false;
            match parsed {
                Ok(response) => {
                    let rows = draft_rows(&response.drafts, folder == SystemFolder::Scheduled);
                    s.drafts = response.drafts;
                    s.view.threads = rows;
                    refresh_rows(s);
                }
                Err(e) => {
                    s.view.notice = or_default_text(e.message, "Couldn't load the drafts.");
                }
            }
        });
    }

    // --- Inboxes, folders, labels and search ----------------------------------------------------------------------

    /// The user picked an inbox by its id (`MailInboxRow::id`).
    pub fn inbox_picked(&self, id: &str) {
        let changed = self.update(|s| {
            let index = s.inboxes.iter().position(|i| i.id == id)?;
            s.selected = index;
            close_thread(s);
            s.view.search.clear();
            s.label_filter = None;
            s.labels.clear();
            s.blocks.clear();
            clear_inbox_scoped(s);
            refresh_rows(s);
            Some(s.inboxes[index].id.clone())
        });
        if let Some(inbox) = changed {
            self.fetch_labels(inbox.clone());
            self.fetch_blocks(inbox);
            self.load_threads();
        }
    }

    /// The user picked a folder by its API id, such as `"trash"`.
    pub fn folder_picked(&self, folder_id: &str) {
        let Some(folder) = SystemFolder::from_id(folder_id) else {
            return;
        };
        self.update(|s| {
            s.folder = folder;
            close_thread(s);
            s.view.search.clear();
            s.label_filter = None;
            refresh_rows(s);
        });
        self.load_threads();
    }

    /// The user picked a label to filter by. `""` clears the filter. The label query ignores the folder.
    pub fn label_picked(&self, name: &str) {
        self.update(|s| {
            s.label_filter = if name.is_empty() {
                None
            } else {
                Some(name.to_owned())
            };
            refresh_rows(s);
        });
        self.load_threads();
    }

    /// The search box changed. A blank search goes back to the folder list.
    pub fn search_changed(&self, text: &str) {
        self.update(|s| s.view.search = text.to_owned());
        self.load_threads();
    }

    // --- Live updates ---------------------------------------------------------------------------------------------

    /// Handles one `MailEvent` from the live socket, as JSON from `types.ts`. Bad JSON is ignored. A new message is
    /// passed to `on_notify` once, and the affected list (and the open thread, if it changed) reloads.
    pub fn on_event(&self, json: &str) {
        let Ok(event) = serde_json::from_str::<WireEvent>(json) else {
            return;
        };
        match event {
            WireEvent::Message {
                inbox_id,
                thread_id,
                message_id,
                subject,
                from,
            } => {
                let notification = self.update(|s| {
                    if s.seen.iter().any(|seen| seen == &message_id) {
                        return None;
                    }
                    s.seen.push(message_id);
                    if s.seen.len() > SEEN_LIMIT {
                        s.seen.remove(0);
                    }
                    Some(MailNotification {
                        inbox_id: inbox_id.clone(),
                        thread_id: thread_id.clone(),
                        sender: display_name(&from),
                        subject,
                    })
                });
                if let Some(notification) = notification {
                    (self.on_notify)(notification);
                }
                self.reload_for(&inbox_id, Some(&thread_id));
            }
            WireEvent::Changed { inbox_id } => self.reload_for(&inbox_id, None),
        }
    }

    /// Reloads the list when `inbox_id` is the selected inbox, and the open thread when it is `thread_id`.
    fn reload_for(&self, inbox_id: &str, thread_id: Option<&str>) {
        let (selected, open) = self.read(|s| {
            (
                s.inbox_id().as_deref() == Some(inbox_id),
                s.view.thread_id.clone(),
            )
        });
        if !selected {
            return;
        }
        self.load_threads();
        if !open.is_empty() && thread_id.is_none_or(|t| t == open.as_str()) {
            self.refetch_open_thread();
        }
    }

    fn reload_open_thread(&self) {
        let open = self.read(|s| s.view.thread_id.clone());
        if !open.is_empty() {
            self.thread_picked(&open);
        }
    }

    /// Opens a conversation from a notification: switches to its inbox and the Inbox folder, then opens it.
    pub fn open_thread(&self, inbox_id: &str, thread_id: &str) {
        let known = self.update(|s| {
            let Some(index) = s.inboxes.iter().position(|i| i.id == inbox_id) else {
                return false;
            };
            s.selected = index;
            close_thread(s);
            s.folder = SystemFolder::Inbox;
            s.label_filter = None;
            clear_inbox_scoped(s);
            s.view.search.clear();
            refresh_rows(s);
            true
        });
        if !known {
            return;
        }
        self.fetch_labels(inbox_id.to_owned());
        self.fetch_blocks(inbox_id.to_owned());
        self.load_threads();
        self.thread_picked(thread_id);
    }

    // --- Conversations --------------------------------------------------------------------------------------------

    /// The user opened a row. In Drafts or Scheduled the row opens its draft in compose. Otherwise it opens the
    /// conversation, and its unread messages are marked as read.
    pub fn thread_picked(&self, thread_id: &str) {
        enum Next {
            Done,
            Fetch(u64, String),
        }
        let next = self.update(|s| {
            if matches!(s.folder, SystemFolder::Drafts | SystemFolder::Scheduled) {
                if let Some(draft) = s.drafts.iter().find(|d| d.id == thread_id).cloned() {
                    close_thread(s);
                    open_draft(s, draft);
                }
                return Next::Done;
            }
            let inbox = match s.inbox_id() {
                Some(id) => id,
                None => return Next::Done,
            };
            s.thread_gen += 1;
            s.thread.clear();
            s.view.thread_id = thread_id.to_owned();
            s.view.thread_subject = s
                .view
                .threads
                .iter()
                .find(|t| t.id == thread_id)
                .map(|t| t.subject.clone())
                .unwrap_or_default();
            s.view.messages.clear();
            s.view.thread_loading = true;
            refresh_rows(s);
            Next::Fetch(s.thread_gen, inbox)
        });
        if let Next::Fetch(generation, inbox) = next {
            let path = format!("/inboxes/{}/threads/{}", enc(&inbox), enc(thread_id));
            self.send_request("GET", path, None, move |me, result| {
                me.on_thread(generation, result);
            });
        }
    }

    fn on_thread(&self, generation: u64, result: Result<Value, MailError>) {
        let parsed = result.and_then(parse::<MessagesResponse>);
        let unread = self.update(|s| {
            if s.thread_gen != generation {
                return None;
            }
            s.view.thread_loading = false;
            match parsed {
                Ok(response) => {
                    let mut messages = response.messages;
                    messages.sort_by(|a, b| a.date.total_cmp(&b.date));
                    let unread_ids: Vec<String> = messages
                        .iter()
                        .filter(|m| !m.read)
                        .map(|m| m.id.clone())
                        .collect();
                    for m in messages.iter_mut() {
                        m.read = true;
                    }
                    s.view.messages = messages.iter().map(message_row).collect();
                    s.thread = messages;
                    refresh_rows(s);
                    match s.inbox_id() {
                        Some(inbox) if !unread_ids.is_empty() => Some((inbox, unread_ids)),
                        _ => None,
                    }
                }
                Err(e) => {
                    s.view.notice = or_default_text(e.message, "Couldn't open that conversation.");
                    None
                }
            }
        });
        if let Some((inbox, ids)) = unread {
            self.mark_read(inbox, ids);
        }
        let invite = self.read(|s: &State| -> Option<(String, String)> {
            if s.thread_gen != generation {
                return None;
            }
            let message = s.thread.iter().rev().find(|m| m.calendar)?;
            let inbox = s.inbox_id()?;
            Some((inbox, message.id.clone()))
        });
        if let Some((inbox, message_id)) = invite {
            self.fetch_invite(generation, inbox, message_id);
        }
    }

    fn mark_read(&self, inbox: String, ids: Vec<String>) {
        let body = PatchBody {
            ids,
            patch: MessagePatch {
                read: Some(true),
                ..Default::default()
            },
        };
        self.send_request(
            "PATCH",
            format!("/inboxes/{}/messages", enc(&inbox)),
            serde_json::to_value(&body).ok(),
            |me, result| match result {
                Ok(_) => me.load_threads(),
                Err(e) => me.notice(or_default_text(
                    e.message,
                    "Couldn't mark the messages as read.",
                )),
            },
        );
    }

    /// The user closed the open conversation.
    pub fn thread_closed(&self) {
        self.update(close_thread);
    }

    /// Moves the open conversation to the archive.
    pub fn thread_archived(&self) {
        self.move_open_thread(SystemFolder::Archive);
    }

    /// Moves the open conversation to the trash.
    pub fn thread_trashed(&self) {
        self.move_open_thread(SystemFolder::Trash);
    }

    fn move_open_thread(&self, folder: SystemFolder) {
        let target = self.update(|s| {
            if s.thread.is_empty() {
                return None;
            }
            let inbox = match s.inbox_id() {
                Some(id) => id,
                None => return None,
            };
            let ids: Vec<String> = s.thread.iter().map(|m| m.id.clone()).collect();
            Some((inbox, ids))
        });
        let Some((inbox, ids)) = target else {
            return;
        };
        let body = PatchBody {
            ids,
            patch: MessagePatch {
                folder: Some(folder.id()),
                ..Default::default()
            },
        };
        self.send_request(
            "PATCH",
            format!("/inboxes/{}/messages", enc(&inbox)),
            serde_json::to_value(&body).ok(),
            |me, result| match result {
                Ok(_) => {
                    me.update(close_thread);
                    me.load_threads();
                }
                Err(e) => me.notice(or_default_text(
                    e.message,
                    "Couldn't move the conversation.",
                )),
            },
        );
    }

    /// Sets the star on one message of the open conversation. The other messages are not changed.
    pub fn star_toggled(&self, message_id: &str, starred: bool) {
        let inbox = self.update(|s| {
            if !s.thread.iter().any(|m| m.id == message_id) {
                return None;
            }
            for m in s.thread.iter_mut() {
                if m.id == message_id {
                    m.starred = starred;
                }
            }
            for row in s.view.messages.iter_mut() {
                if row.id == message_id {
                    row.starred = starred;
                }
            }
            s.inbox_id()
        });
        let Some(inbox) = inbox else {
            return;
        };
        let body = PatchBody {
            ids: vec![message_id.to_owned()],
            patch: MessagePatch {
                starred: Some(starred),
                ..Default::default()
            },
        };
        self.send_request(
            "PATCH",
            format!("/inboxes/{}/messages", enc(&inbox)),
            serde_json::to_value(&body).ok(),
            |me, result| {
                if let Err(e) = result {
                    // Reload the conversation so the stars match the server again.
                    me.reload_open_thread();
                    me.notice(or_default_text(e.message, "Couldn't star the message."));
                }
            },
        );
    }

    /// Adds the label to every message of the open conversation, or removes it when they all have it.
    pub fn label_toggled(&self, name: &str) {
        let target = self.update(|s| {
            if s.thread.is_empty() {
                return None;
            }
            let inbox = match s.inbox_id() {
                Some(id) => id,
                None => return None,
            };
            let applied = s.thread.iter().all(|m| m.labels.iter().any(|l| l == name));
            let ids: Vec<String> = s.thread.iter().map(|m| m.id.clone()).collect();
            Some((inbox, ids, applied))
        });
        let Some((inbox, ids, applied)) = target else {
            return;
        };
        let patch = if applied {
            MessagePatch {
                remove_labels: Some(vec![name.to_owned()]),
                ..Default::default()
            }
        } else {
            MessagePatch {
                add_labels: Some(vec![name.to_owned()]),
                ..Default::default()
            }
        };
        let body = PatchBody { ids, patch };
        self.send_request(
            "PATCH",
            format!("/inboxes/{}/messages", enc(&inbox)),
            serde_json::to_value(&body).ok(),
            |me, result| match result {
                Ok(_) => me.reload_open_thread(),
                Err(e) => me.notice(or_default_text(e.message, "Couldn't change the label.")),
            },
        );
    }

    /// The download path for an attachment of a message in the selected inbox. It is relative to the mail API root.
    /// `message_id` is the message's primary key (`MailMessageRow::id`).
    pub fn attachment_path(&self, message_id: &str, id: &str) -> String {
        let inbox = self.read(|s| s.inbox_id()).unwrap_or_default();
        format!(
            "/inboxes/{}/attachments/{}?msg={}",
            enc(&inbox),
            enc(id),
            enc(message_id)
        )
    }

    /// Downloads an attachment of the open conversation. `done` gets the file name and the bytes. The app saves them.
    pub fn attachment_opened(&self, message_id: &str, id: &str, done: DownloadDone) {
        let (path, filename) = self.read(|s| {
            let inbox = s.inbox_id().unwrap_or_default();
            let filename = s
                .thread
                .iter()
                .find(|m| m.id == message_id)
                .and_then(|m| m.attachments.iter().find(|a| a.id == id))
                .map(|a| a.filename.clone())
                .unwrap_or_else(|| id.to_owned());
            let path = format!(
                "/inboxes/{}/attachments/{}?msg={}",
                enc(&inbox),
                enc(id),
                enc(message_id)
            );
            (path, filename)
        });
        self.transport.download(
            &path,
            Box::new(move |result| done(result.map(|bytes| (filename, bytes)))),
        );
    }

    // --- Compose --------------------------------------------------------------------------------------------------

    /// Opens a blank compose dialog from the selected inbox, with its signature. Works before the first load has
    /// finished.
    pub fn compose_new(&self) {
        self.update(|s| {
            reset_session(s);
            let from = default_sender(s, &[]);
            let block = sender_signature(s, from);
            s.session.sig_block = block.clone();
            s.session.sig_from = from;
            s.view.compose = MailComposeData {
                from_index: from,
                body: block.unwrap_or_default(),
                ..Default::default()
            };
            s.view.compose_open = true;
            refresh_rows(s);
        });
    }

    /// Replies to the last message of the open conversation. `all` adds the other recipients. The signature is
    /// added once, after the quote.
    pub fn reply(&self, all: bool) {
        self.update(|s| {
            let Some(last) = s.thread.last().cloned() else {
                return;
            };
            let target = last
                .reply_to
                .as_ref()
                .and_then(|r| r.first())
                .cloned()
                .unwrap_or_else(|| last.from.clone());
            let mut cc: Vec<Address> = Vec::new();
            if all {
                for a in last.to.iter().chain(last.cc.iter()) {
                    let duplicate = cc
                        .iter()
                        .any(|c| c.address.eq_ignore_ascii_case(&a.address));
                    let is_target = a.address.eq_ignore_ascii_case(&target.address);
                    if duplicate || is_target || s.is_own(&a.address) {
                        continue;
                    }
                    cc.push(a.clone());
                }
            }
            let prefer: Vec<Address> = last.to.iter().chain(last.cc.iter()).cloned().collect();
            reset_session(s);
            let from = default_sender(s, &prefer);
            let block = sender_signature(s, from);
            s.session.reply = Some(reply_context(&last));
            s.session.sig_block = block.clone();
            s.session.sig_from = from;
            s.view.compose = MailComposeData {
                from_index: from,
                to: format_list(std::slice::from_ref(&target)),
                cc: format_list(&cc),
                subject: prefixed(&last.subject, "Re:"),
                body: format!("{}{}", quoted_text(&last), block.unwrap_or_default()),
                ..Default::default()
            };
            s.view.compose_open = true;
            refresh_rows(s);
        });
    }

    /// Forwards the last message of the open conversation. Its attachments are forwarded too. They belong to this
    /// inbox, so the server accepts their keys.
    pub fn forward(&self) {
        self.update(|s| {
            let Some(last) = s.thread.last().cloned() else {
                return;
            };
            reset_session(s);
            s.session.attachments = last.attachments.clone();
            s.session.att_inbox = s.inbox_id();
            s.view.compose = MailComposeData {
                from_index: default_sender(s, &[]),
                subject: prefixed(&last.subject, "Fwd:"),
                body: forwarded_text(&last),
                ..Default::default()
            };
            s.view.compose_open = true;
            refresh_rows(s);
        });
    }

    /// The compose dialog was dismissed. This never deletes a saved draft: it stays on the server. Uploads still in
    /// flight are dropped when they finish.
    pub fn compose_closed(&self) {
        self.update(|s| {
            reset_session(s);
            s.view.compose = MailComposeData::default();
            s.view.compose_open = false;
            refresh_rows(s);
        });
    }

    /// Uploads a file into the compose dialog. A file is refused when it is over the attachment limit, when it would
    /// take the attachments over the total limit (counting uploads in flight), or when the message already has the
    /// maximum number of attachments.
    pub fn attach_file(&self, filename: &str, mime: &str, bytes: Vec<u8>) {
        let size = bytes.len() as u64;
        let target = self.update(|s| {
            if !s.view.compose_open {
                return None;
            }
            let sender = match sender_at(s, s.view.compose.from_index) {
                Some(sender) => sender,
                None => {
                    s.view.compose.error = "Choose a sender before attaching a file.".to_owned();
                    return None;
                }
            };
            let count = s.session.attachments.len() + s.session.uploads as usize;
            let total: u64 =
                s.session.attachments.iter().map(|a| a.size).sum::<u64>() + s.session.pending_bytes;
            let problem = if size > MAX_ATTACHMENT_BYTES {
                Some("That file is over 18 MB.".to_owned())
            } else if total + size > MAX_ATTACHMENT_BYTES {
                Some("The attachments together can't exceed 18 MB.".to_owned())
            } else if count >= MAX_ATTACHMENTS {
                Some(format!(
                    "A message can have at most {MAX_ATTACHMENTS} attachments."
                ))
            } else {
                None
            };
            if let Some(message) = problem {
                s.view.compose.error = message;
                return None;
            }
            s.session.uploads += 1;
            s.session.pending_bytes += size;
            s.session.att_inbox.get_or_insert_with(|| sender.id.clone());
            refresh_rows(s);
            Some((sender.id, s.session.generation))
        });
        let Some((inbox, generation)) = target else {
            return;
        };
        let path = format!("/inboxes/{}/attachments", enc(&inbox));
        let me = self.clone();
        self.transport.upload(
            &path,
            filename,
            mime,
            bytes,
            Box::new(move |result| me.on_uploaded(generation, size, result)),
        );
    }

    fn on_uploaded(&self, generation: u64, size: u64, result: Result<Value, MailError>) {
        let parsed = result.and_then(parse::<AttachmentMeta>);
        self.update(|s| {
            // A result from a compose that has since closed or changed is dropped.
            if s.session.generation != generation {
                return;
            }
            s.session.uploads = s.session.uploads.saturating_sub(1);
            s.session.pending_bytes = s.session.pending_bytes.saturating_sub(size);
            match parsed {
                Ok(meta) => s.session.attachments.push(meta),
                Err(e) => {
                    s.view.compose.error = or_default_text(e.message, "Couldn't attach the file.")
                }
            }
            refresh_rows(s);
        });
    }

    /// Removes a file from the compose dialog. The stored object stays on the server.
    pub fn compose_attachment_removed(&self, id: &str) {
        self.update(|s| {
            s.session.attachments.retain(|a| a.id != id);
            refresh_rows(s);
        });
    }

    /// Sends the message. The draft is saved first with its schedule cleared, then sent by its id, so the server sends
    /// the stored copy atomically and deletes the draft. If the draft lives in another inbox, the old copy is cleared and
    /// removed once the new one is saved. It waits for uploads. A failure keeps the dialog open with the user's text.
    /// While a save, schedule or send is in flight, further calls are ignored.
    pub fn compose_send(&self, data: MailComposeData) {
        enum Step {
            Stop,
            Save(String, String, Box<MessageBody>, u64, Option<String>),
        }
        self.retry_stale();
        let step = self.update(|s| {
            if s.session.busy || s.view.compose.sending {
                return Step::Stop;
            }
            let mut data = data;
            data.error.clear();
            data.sending = false;
            if s.session.uploads > 0 {
                data.error = "Wait for the uploads to finish.".to_owned();
                s.view.compose = data;
                return Step::Stop;
            }
            apply_from_change(s, &mut data);
            let sender = sender_at(s, data.from_index);
            let (target, mut body) = match build_send(&data, sender.as_ref(), &s.session) {
                Ok(built) => built,
                Err(message) => {
                    data.error = message;
                    s.view.compose = data;
                    return Step::Stop;
                }
            };
            // Sending now replaces any schedule: the saved copy has none.
            body.scheduled_at = None;
            let old = match move_source(s, &target) {
                Ok(old) => old,
                Err(message) => {
                    data.error = message;
                    s.view.compose = data;
                    return Step::Stop;
                }
            };
            let id = match s.session.draft_id.clone() {
                Some(id) => id,
                None => {
                    let id = (self.new_id)();
                    s.session.draft_id = Some(id.clone());
                    id
                }
            };
            data.sending = true;
            s.session.busy = true;
            let generation = s.session.generation;
            s.view.compose = data;
            refresh_rows(s);
            Step::Save(target, id, Box::new(body), generation, old)
        });
        if let Step::Save(target, id, body, generation, old) = step {
            let body = *body;
            self.put_copy(generation, target, id, body, old, After::Send);
        }
    }

    /// Saves a draft copy to `target`. When the draft lives in another inbox (`old`), that old copy is first cleared of
    /// its schedule, so it can never be sent by the scheduler. The new copy is saved next. The old copy is removed last.
    fn put_copy(
        &self,
        generation: u64,
        target: String,
        id: String,
        body: MessageBody,
        old: Option<String>,
        after: After,
    ) {
        match old {
            Some(old_inbox) => {
                let mut cleared = body.clone();
                cleared.scheduled_at = None;
                let path = format!("/inboxes/{}/drafts/{}", enc(&old_inbox), enc(&id));
                self.send_request(
                    "PUT",
                    path,
                    serde_json::to_value(&cleared).ok(),
                    move |me, result| match result {
                        Ok(_) => {
                            me.put_target(generation, target, id, body, Some(old_inbox), after)
                        }
                        Err(e) => me.fail_put(
                            generation,
                            after,
                            or_default_text(
                                e.message,
                                "Couldn't move the draft. Its copy in the old inbox is unchanged.",
                            ),
                        ),
                    },
                );
            }
            None => self.put_target(generation, target, id, body, None, after),
        }
    }

    fn put_target(
        &self,
        generation: u64,
        target: String,
        id: String,
        body: MessageBody,
        old: Option<String>,
        after: After,
    ) {
        let path = format!("/inboxes/{}/drafts/{}", enc(&target), enc(&id));
        let value = serde_json::to_value(&body).ok();
        self.send_request("PUT", path, value, move |me, result| match result {
            Ok(_) => me.on_copy_saved(generation, target, id, old, after),
            Err(e) => me.fail_put(
                generation,
                after,
                or_default_text(e.message, "Couldn't save the draft."),
            ),
        });
    }

    /// The new copy is saved. The session records where it lives. The old copy, if any, is removed, and then the
    /// operation continues. A session that has ended keeps its old copy, which is already cleared of its schedule.
    fn on_copy_saved(
        &self,
        generation: u64,
        target: String,
        id: String,
        old: Option<String>,
        after: After,
    ) {
        let current = self.update(|s| {
            if s.session.generation != generation {
                return false;
            }
            s.session.draft_inbox = Some(target.clone());
            s.session.saved = true;
            true
        });
        if !current {
            return;
        }
        match old {
            Some(old_inbox) => {
                let path = format!("/inboxes/{}/drafts/{}", enc(&old_inbox), enc(&id));
                let (removed_inbox, removed_id) = (old_inbox.clone(), id.clone());
                self.send_request("DELETE", path, None, move |me, result| {
                    // Continue first, so a stale-copy notice is not overwritten by the save's own notice.
                    me.continue_after_copy(generation, target, id, after);
                    me.on_old_removed(removed_inbox, removed_id, result);
                });
            }
            None => self.continue_after_copy(generation, target, id, after),
        }
    }

    fn continue_after_copy(&self, generation: u64, target: String, id: String, after: After) {
        match after {
            After::Save(restore) => self.finish_save(generation, restore),
            After::Send => self.post_send(generation, target, id),
        }
    }

    fn post_send(&self, generation: u64, inbox: String, id: String) {
        let current = self.read(|s| s.session.generation == generation);
        if !current {
            return;
        }
        self.send_request(
            "POST",
            format!("/inboxes/{}/send", enc(&inbox)),
            Some(serde_json::json!({ "draftId": id })),
            move |me, result| me.on_send_done(generation, result),
        );
    }

    /// A save or send failed before it finished. The dialog stays open. A schedule reverts to its previous value.
    fn fail_put(&self, generation: u64, after: After, message: String) {
        self.update(|s| {
            if s.session.generation != generation {
                return;
            }
            s.session.busy = false;
            match after {
                After::Save(restore) => {
                    if let Some(previous) = restore {
                        s.session.scheduled_at = previous;
                    }
                    s.view.compose.error = message;
                }
                After::Send => {
                    s.view.compose.sending = false;
                    s.view.compose.error = message;
                }
            }
            refresh_rows(s);
        });
    }

    /// The send by draft id finished. A success closes the dialog and shows any warning from the server. A failure
    /// keeps the dialog open. The list reloads either way, since a partial send keeps its draft.
    fn on_send_done(&self, generation: u64, result: Result<Value, MailError>) {
        match result {
            Ok(value) => {
                let notice = value
                    .get("warning")
                    .and_then(Value::as_str)
                    .map(warning_text)
                    .unwrap_or_else(|| "Message sent.".to_owned());
                self.update(|s| {
                    if s.session.generation == generation {
                        reset_session(s);
                        s.view.compose = MailComposeData::default();
                        s.view.compose_open = false;
                        refresh_rows(s);
                    }
                    s.view.notice = notice;
                });
            }
            Err(e) => {
                let message = send_by_draft_error(&e);
                self.update(|s| {
                    if s.session.generation == generation {
                        s.session.busy = false;
                        s.view.compose.sending = false;
                        s.view.compose.error = message;
                    } else {
                        s.view.notice = message;
                    }
                });
            }
        }
        self.load_threads();
    }

    /// The From changed in the open compose. The user's fields in `data` are kept as they are. The index changes only
    /// when it names a sender. The signature is swapped at once when the user has not edited it.
    pub fn compose_from_changed(&self, index: i32, data: MailComposeData) {
        self.update(|s| {
            if !s.view.compose_open {
                return;
            }
            let mut data = data;
            data.from_index = if sender_at(s, index).is_some() {
                index
            } else {
                s.view.compose.from_index
            };
            data.sending = s.view.compose.sending;
            apply_from_change(s, &mut data);
            s.view.compose = data;
            refresh_rows(s);
        });
    }

    /// Saves the compose dialog as a server draft under this session's id. Repeated saves reuse the id. The dialog
    /// stays open.
    pub fn compose_save(&self, data: MailComposeData) {
        self.save_draft(data, None);
    }

    /// Saves the compose dialog as a draft that the server sends at `at_ms` (epoch milliseconds). The time must be in
    /// the future, the recipients must be valid, and the server must have sending set up. Uploads must have finished.
    pub fn compose_schedule(&self, data: MailComposeData, at_ms: f64) {
        self.save_draft(data, Some(at_ms));
    }

    /// Turns a scheduled draft back into a normal draft. It stays in Drafts with the same id.
    pub fn schedule_cancelled(&self, id: &str) {
        enum Step {
            Stop,
            Put(String, Box<MessageBody>),
        }
        let step = self.update(|s| {
            let Some(inbox) = s.inbox_id() else {
                return Step::Stop;
            };
            if s.session.draft_id.as_deref() == Some(id) {
                s.session.scheduled_at = None;
                let sender = sender_at(s, s.view.compose.from_index);
                let Some(sender) = sender else {
                    return Step::Stop;
                };
                let body = message_body(&s.view.compose, &sender, &s.session);
                let target = s
                    .session
                    .draft_inbox
                    .clone()
                    .unwrap_or_else(|| sender.id.clone());
                return Step::Put(target, Box::new(body));
            }
            let Some(record) = s.drafts.iter().find(|d| d.id == id).cloned() else {
                return Step::Stop;
            };
            let body = MessageBody {
                from: record.from,
                to: record.to,
                cc: record.cc,
                bcc: record.bcc,
                subject: record.subject,
                html_body: record.html_body,
                text_body: record.text_body,
                in_reply_to: record.in_reply_to,
                references: record.references,
                attachments: record.attachments,
                scheduled_at: None,
            };
            Step::Put(inbox, Box::new(body))
        });
        if let Step::Put(inbox, body) = step {
            let body = *body;
            let id = id.to_owned();
            self.send_request(
                "PUT",
                format!("/inboxes/{}/drafts/{}", enc(&inbox), enc(&id)),
                serde_json::to_value(&body).ok(),
                move |me, result| match result {
                    Ok(_) => {
                        me.update(|s| {
                            if s.session.draft_id.as_deref() == Some(id.as_str()) {
                                s.session.scheduled_at = None;
                            }
                            s.view.notice = "Moved back to drafts.".to_owned();
                        });
                        me.load_threads();
                    }
                    Err(e) => me.notice(or_default_text(e.message, "Couldn't change the draft.")),
                },
            );
        }
    }

    /// Shared by save and schedule. `at_ms` is `Some` to schedule. A save or schedule is ignored while another is in
    /// flight. On failure the dialog stays open, and a schedule reverts to its previous value.
    fn save_draft(&self, data: MailComposeData, at_ms: Option<f64>) {
        enum Step {
            Stop,
            Save(
                String,
                String,
                Box<MessageBody>,
                u64,
                Option<Option<f64>>,
                Option<String>,
            ),
        }
        self.retry_stale();
        let step = self.update(|s| {
            if s.session.busy {
                return Step::Stop;
            }
            let mut data = data;
            data.error.clear();
            if let Some(at) = at_ms {
                if !s.view.can_send {
                    data.error = "Scheduling needs sending set up on this server.".to_owned();
                    s.view.compose = data;
                    return Step::Stop;
                }
                if !at.is_finite() || at <= (self.now_ms)() {
                    data.error = "Pick a time in the future.".to_owned();
                    s.view.compose = data;
                    return Step::Stop;
                }
                if let Err(message) =
                    validate_recipients(&data).and_then(|_| check_message_limits(&data, &s.session))
                {
                    data.error = message;
                    s.view.compose = data;
                    return Step::Stop;
                }
                if s.session.uploads > 0 {
                    data.error = "Wait for the uploads to finish.".to_owned();
                    s.view.compose = data;
                    return Step::Stop;
                }
            }
            apply_from_change(s, &mut data);
            let Some(sender) = sender_at(s, data.from_index) else {
                data.error = "Choose a sender.".to_owned();
                s.view.compose = data;
                return Step::Stop;
            };
            let old = match move_source(s, &sender.id) {
                Ok(old) => old,
                Err(message) => {
                    data.error = message;
                    s.view.compose = data;
                    return Step::Stop;
                }
            };
            let previous = s.session.scheduled_at;
            let id = match s.session.draft_id.clone() {
                Some(id) => id,
                None => {
                    let id = (self.new_id)();
                    s.session.draft_id = Some(id.clone());
                    id
                }
            };
            if let Some(at) = at_ms {
                s.session.scheduled_at = Some(at);
            }
            s.session.busy = true;
            let body = message_body(&data, &sender, &s.session);
            let generation = s.session.generation;
            s.view.compose = data;
            refresh_rows(s);
            Step::Save(
                sender.id.clone(),
                id,
                Box::new(body),
                generation,
                at_ms.map(|_| previous),
                old,
            )
        });
        if let Step::Save(target, id, body, generation, restore, old) = step {
            let body = *body;
            self.put_copy(generation, target, id, body, old, After::Save(restore));
        }
    }

    /// The save finished. A schedule that saved closes the dialog. A plain save shows "Draft saved.".
    fn finish_save(&self, generation: u64, restore: Option<Option<f64>>) {
        let refresh_list = self.update(|s| {
            if s.session.generation != generation {
                return false;
            }
            s.session.busy = false;
            match restore {
                Some(_) => {
                    reset_session(s);
                    s.view.compose = MailComposeData::default();
                    s.view.compose_open = false;
                    s.view.notice = "Scheduled.".to_owned();
                }
                None => {
                    s.view.compose.error.clear();
                    s.view.notice = "Draft saved.".to_owned();
                }
            }
            refresh_rows(s);
            matches!(s.folder, SystemFolder::Drafts | SystemFolder::Scheduled)
        });
        if refresh_list {
            self.load_threads();
        }
    }

    /// Records the result of removing an old copy. A failure leaves the copy as stale. Saves and sends are refused
    /// until it is removed, so the copy can never be sent by mistake.
    fn on_old_removed(&self, inbox: String, id: String, result: Result<Value, MailError>) {
        self.update(|s| match result {
            Ok(_) => {
                if s.stale.as_ref() == Some(&(inbox.clone(), id.clone())) {
                    s.stale = None;
                }
            }
            Err(e) => {
                if s.inboxes.iter().any(|i| i.id == inbox) {
                    s.stale = Some((inbox.clone(), id.clone()));
                }
                s.view.notice = format!(
                    "The draft's old copy couldn't be removed ({}). It will be removed before the next save or send.",
                    or_default_text(e.message, "error")
                );
            }
        });
    }

    /// Retries removing a stale old copy. Called before each save and send.
    fn retry_stale(&self) {
        let stale = self.read(|s| s.stale.clone());
        if let Some((inbox, id)) = stale {
            let path = format!("/inboxes/{}/drafts/{}", enc(&inbox), enc(&id));
            self.send_request("DELETE", path, None, move |me, result| {
                me.on_old_removed(inbox, id, result);
            });
        }
    }

    // --- Recipients, contacts, invites and events -----------------------------------------------------------------

    /// A recipient field changed. Suggestions come from the contacts that match the last, unfinished address. The text
    /// the user is typing is kept as it is.
    pub fn recipient_edited(&self, field: &str, text: &str) {
        let query = last_entry(text).to_owned();
        let target = self.update(|s| {
            s.typed = Some((field.to_owned(), text.to_owned()));
            s.suggest_gen += 1;
            s.view.suggestions_field = field.to_owned();
            s.view.suggestions.clear();
            if query.is_empty() {
                return None;
            }
            match s.inbox_id() {
                Some(inbox) => Some((s.suggest_gen, inbox)),
                None => None,
            }
        });
        let Some((generation, inbox)) = target else {
            return;
        };
        let path = format!(
            "/inboxes/{}/contacts?q={}&limit=5",
            enc(&inbox),
            enc(&query)
        );
        let field = field.to_owned();
        self.send_request("GET", path, None, move |me, result| {
            me.on_suggestions(generation, field, result);
        });
    }

    fn on_suggestions(&self, generation: u64, field: String, result: Result<Value, MailError>) {
        let parsed = result.and_then(parse::<ContactsResponse>);
        self.update(|s| {
            if s.suggest_gen != generation || s.view.suggestions_field != field {
                return;
            }
            if let Ok(response) = parsed {
                s.view.suggestions = response
                    .contacts
                    .into_iter()
                    .take(5)
                    .map(contact_row)
                    .collect();
            }
        });
    }

    /// A suggestion was picked. Only the unfinished address of `field` is replaced. The other entries stay, including
    /// quoted names that contain commas.
    pub fn suggestion_picked(&self, field: &str, address: &str) {
        self.update(|s| {
            let text = match s.typed.as_ref() {
                Some((typed_field, typed)) if typed_field == field => typed.clone(),
                _ => field_text(&s.view.compose, field),
            };
            let new_text = replace_last_entry(&text, address);
            match field {
                "to" => s.view.compose.to = new_text.clone(),
                "cc" => s.view.compose.cc = new_text.clone(),
                "bcc" => s.view.compose.bcc = new_text.clone(),
                _ => return,
            }
            s.typed = Some((field.to_owned(), new_text));
            s.suggest_gen += 1;
            s.view.suggestions.clear();
            s.view.suggestions_field.clear();
        });
    }

    /// Opens the contacts dialog and loads the saved and suggested contacts of the selected inbox.
    pub fn contacts_requested(&self) {
        let query = self.update(|s| {
            s.view.contacts_open = true;
            s.view.contacts_error.clear();
            s.view.contacts_search.clone()
        });
        self.fetch_contacts(query);
    }

    pub fn contacts_closed(&self) {
        self.update(|s| s.view.contacts_open = false);
    }

    /// The contacts search changed. The list shows the matches.
    pub fn contacts_search_changed(&self, text: &str) {
        self.update(|s| s.view.contacts_search = text.to_owned());
        self.fetch_contacts(text.to_owned());
    }

    fn fetch_contacts(&self, query: String) {
        let target = self.update(|s| {
            s.contacts_gen += 1;
            s.inbox_id().map(|inbox| (s.contacts_gen, inbox))
        });
        let Some((generation, inbox)) = target else {
            return;
        };
        let path = format!(
            "/inboxes/{}/contacts?q={}&limit=100",
            enc(&inbox),
            enc(&query)
        );
        self.send_request("GET", path, None, move |me, result| {
            me.on_contacts(generation, result)
        });
    }

    fn on_contacts(&self, generation: u64, result: Result<Value, MailError>) {
        let parsed = result.and_then(parse::<ContactsResponse>);
        self.update(|s| {
            if s.contacts_gen != generation {
                return;
            }
            match parsed {
                Ok(response) => {
                    s.view.contacts = response.contacts.into_iter().map(contact_row).collect();
                    s.view.contacts_error.clear();
                }
                Err(e) => {
                    s.view.contacts_error =
                        or_default_text(e.message, "Couldn't load the contacts.")
                }
            }
        });
    }

    /// Saves a contact in the selected inbox. The name may be empty.
    pub fn contact_saved(&self, address: &str, name: &str) {
        let address = address.trim().to_owned();
        let name = name.trim().to_owned();
        if !is_plausible_address(&address) {
            self.update(|s| s.view.contacts_error = "Enter a valid email address.".to_owned());
            return;
        }
        let Some(inbox) = self.read(|s| s.inbox_id()) else {
            return;
        };
        let body = serde_json::json!({ "address": address, "name": name });
        self.send_request(
            "PUT",
            format!("/inboxes/{}/contacts", enc(&inbox)),
            Some(body),
            move |me, result| match result {
                Ok(_) => {
                    me.update(|s| s.view.contacts_error.clear());
                    me.reload_contacts();
                }
                Err(e) => me.update(|s| s.view.contacts_error = contact_error_text(&e)),
            },
        );
    }

    /// Removes a saved contact from the selected inbox.
    pub fn contact_deleted(&self, address: &str) {
        let Some(inbox) = self.read(|s| s.inbox_id()) else {
            return;
        };
        let body = serde_json::json!({ "address": address.trim() });
        self.send_request(
            "DELETE",
            format!("/inboxes/{}/contacts", enc(&inbox)),
            Some(body),
            move |me, result| match result {
                Ok(_) => me.reload_contacts(),
                Err(e) => me.update(|s| s.view.contacts_error = contact_error_text(&e)),
            },
        );
    }

    /// Adds the sender of a message in the open conversation to the contacts.
    pub fn sender_saved(&self, message_id: &str) {
        let found = self.read(|s| {
            s.thread.iter().find(|m| m.id == message_id).map(|m| {
                (
                    m.from.address.clone(),
                    m.from.name.clone().unwrap_or_default(),
                )
            })
        });
        if let Some((address, name)) = found {
            self.contact_saved(&address, &name);
        }
    }

    fn reload_contacts(&self) {
        let query = self.read(|s| s.view.contacts_search.clone());
        self.fetch_contacts(query);
    }

    /// Answers an invitation. `status` is "accepted", "tentative" or "declined". The reply goes out from the
    /// invited address, and the server records it once it is delivered.
    pub fn invite_replied(&self, message_id: &str, status: &str) {
        let wire = match status {
            "accepted" => "ACCEPTED",
            "tentative" => "TENTATIVE",
            "declined" => "DECLINED",
            _ => return,
        };
        let target = self.update(|s| {
            let invite = &s.view.invite;
            if invite.message_id != message_id || invite.sending || !invite.can_reply {
                return None;
            }
            let inbox = match s.inbox_id() {
                Some(inbox) => inbox,
                None => return None,
            };
            s.view.invite.sending = true;
            s.view.invite.note.clear();
            Some(inbox)
        });
        let Some(inbox) = target else {
            return;
        };
        let status = status.to_owned();
        self.send_request(
            "POST",
            format!("/inboxes/{}/messages/{}/rsvp", enc(&inbox), enc(message_id)),
            Some(serde_json::json!({ "status": wire })),
            move |me, result| me.on_rsvp(status, result),
        );
    }

    fn on_rsvp(&self, status: String, result: Result<Value, MailError>) {
        self.update(|s| {
            s.view.invite.sending = false;
            match result {
                Ok(_) => {
                    s.view.invite.status = status;
                    s.view.invite.note = "Reply sent.".to_owned();
                }
                Err(e) => {
                    let (note, cannot_reply) = rsvp_error_text(&e);
                    s.view.invite.note = note;
                    if cannot_reply {
                        s.view.invite.can_reply = false;
                    }
                }
            }
        });
    }

    /// Downloads the calendar part of an invitation as an `.ics` file. `done` gets the file name and the bytes.
    pub fn invite_download(&self, message_id: &str, done: DownloadDone) {
        let inbox = self.read(|s| s.inbox_id()).unwrap_or_default();
        let path = format!(
            "/inboxes/{}/messages/{}/calendar",
            enc(&inbox),
            enc(message_id)
        );
        self.transport.download(
            &path,
            Box::new(move |result| done(result.map(|bytes| ("invite.ics".to_owned(), bytes)))),
        );
    }

    /// Opens the New event form.
    pub fn event_requested(&self) {
        self.update(|s| {
            s.view.event = MailEventDraft::default();
            s.view.event_open = true;
        });
    }

    pub fn event_closed(&self) {
        self.update(|s| {
            s.view.event_open = false;
            s.view.event = MailEventDraft::default();
        });
    }

    /// Sends the event as an invitation. `start_ms` and `end_ms` are UTC epoch milliseconds, and the app converts its
    /// local times. On failure the form stays open with everything the user entered.
    pub fn event_send(&self, data: MailEventDraft, start_ms: f64, end_ms: f64) {
        enum Step {
            Stop,
            Send(String, serde_json::Value),
        }
        let step = self.update(|s| {
            if s.view.event.sending {
                return Step::Stop;
            }
            let mut data = data;
            data.error.clear();
            data.sending = false;
            let problem = if data.title.trim().is_empty() {
                Some("Add a title.".to_owned())
            } else if !start_ms.is_finite() || !end_ms.is_finite() || end_ms <= start_ms {
                Some("The end must be after the start.".to_owned())
            } else if !s.view.can_send {
                Some("Sending needs to be set up on this server.".to_owned())
            } else {
                let to = parse_recipients(&data.to);
                match to.iter().find(|a| !is_plausible_address(&a.address)) {
                    _ if to.is_empty() => Some("Add at least one invitee.".to_owned()),
                    Some(bad) => Some(format!("\"{}\" isn't a valid email address.", bad.address)),
                    None => None,
                }
            };
            if let Some(message) = problem {
                data.error = message;
                s.view.event = data;
                return Step::Stop;
            }
            let fallback = default_sender(s, &[]);
            let Some(sender) = sender_at(s, fallback) else {
                data.error = "Choose a sender.".to_owned();
                s.view.event = data;
                return Step::Stop;
            };
            let mut body = serde_json::json!({
                "from": sender.address,
                "to": parse_recipients(&data.to),
                "summary": data.title.trim(),
                "start": iso_utc(start_ms),
                "end": iso_utc(end_ms),
            });
            if !data.location.trim().is_empty() {
                body["location"] = Value::String(data.location.trim().to_owned());
            }
            if !data.description.trim().is_empty() {
                body["description"] = Value::String(data.description.clone());
            }
            data.sending = true;
            s.view.event = data;
            Step::Send(sender.id.clone(), body)
        });
        if let Step::Send(inbox, body) = step {
            let kept = self.read(|s| s.view.event.clone());
            self.send_request(
                "POST",
                format!("/inboxes/{}/invites", enc(&inbox)),
                Some(body),
                move |me, result| me.on_event_sent(kept, result),
            );
        }
    }

    fn on_event_sent(&self, kept: MailEventDraft, result: Result<Value, MailError>) {
        match result {
            Ok(_) => self.update(|s| {
                s.view.event_open = false;
                s.view.event = MailEventDraft::default();
                s.view.notice = "Invitation sent.".to_owned();
            }),
            Err(e) => {
                let message = event_error_text(&e);
                self.update(|s| {
                    let mut data = kept;
                    data.sending = false;
                    data.error = message;
                    s.view.event = data;
                });
            }
        }
    }

    /// Clears everything: the inbox list, the open conversation, compose, settings and the forms. Replies still in
    /// flight become stale and change nothing. Used on sign-out and when the user switches accounts.
    pub fn reset(&self) {
        self.update(|s| {
            let load_gen = s.load_gen + 1;
            let list_gen = s.list_gen + 1;
            let thread_gen = s.thread_gen + 1;
            let session_gen = s.session.generation + 1;
            let suggest_gen = s.suggest_gen + 1;
            let contacts_gen = s.contacts_gen + 1;
            let invite_gen = s.invite_gen + 1;
            let can_create = s.view.can_create;
            *s = State::blank(can_create);
            s.load_gen = load_gen;
            s.list_gen = list_gen;
            s.thread_gen = thread_gen;
            s.session.generation = session_gen;
            s.suggest_gen = suggest_gen;
            s.contacts_gen = contacts_gen;
            s.invite_gen = invite_gen;
        });
    }

    /// Loads the invitation of the newest calendar message in the open conversation, when there is one.
    fn fetch_invite(&self, thread_gen: u64, inbox: String, message_id: String) {
        let invite_gen = self.update(|s| {
            s.invite_gen += 1;
            s.view.invite = MailInviteData::default();
            s.invite_gen
        });
        let path = format!(
            "/inboxes/{}/messages/{}/invite",
            enc(&inbox),
            enc(&message_id)
        );
        let id = message_id.clone();
        self.send_request("GET", path, None, move |me, result| {
            me.on_invite(thread_gen, invite_gen, id, result);
        });
    }

    fn on_invite(
        &self,
        thread_gen: u64,
        invite_gen: u64,
        message_id: String,
        result: Result<Value, MailError>,
    ) {
        let parsed = result.and_then(parse::<InviteResponse>);
        self.update(|s| {
            if s.thread_gen != thread_gen || s.invite_gen != invite_gen {
                return;
            }
            // A message that is not a readable invitation shows no card.
            let Ok(response) = parsed else {
                return;
            };
            s.view.invite = invite_view(
                &response.invite,
                &message_id,
                s.view.can_send,
                &*self.format_time,
            );
        });
    }
    // --- Settings -------------------------------------------------------------------------------------------------

    pub fn settings_open(&self) {
        self.update(|s| {
            s.view.settings_open = true;
            s.view.settings_error.clear();
        });
        if let Some(inbox) = self.read(|s| s.inbox_id()) {
            self.fetch_labels(inbox.clone());
            self.fetch_blocks(inbox.clone());
            self.fetch_signature(inbox);
        }
    }

    pub fn settings_closed(&self) {
        self.update(|s| {
            s.view.settings_open = false;
            s.view.settings_error.clear();
        });
    }

    /// Saves the selected inbox's signature as plain text, with its escaped HTML form.
    pub fn signature_save(&self, text: &str) {
        let Some(inbox) = self.update(|s| {
            let inbox = s.inbox_id();
            if inbox.is_some() {
                s.view.settings_saving = true;
                s.view.settings_error.clear();
            }
            inbox
        }) else {
            return;
        };
        let body = serde_json::json!({ "html": plain_html(text), "text": text });
        let key = inbox.clone();
        let saved_text = text.to_owned();
        self.send_request(
            "PUT",
            format!("/inboxes/{}/signature", enc(&inbox)),
            Some(body),
            move |me, result| match result {
                Ok(_) => me.update(|s| {
                    s.signatures.insert(key, saved_text);
                    s.view.settings_saving = false;
                    s.view.notice = "Signature saved.".to_owned();
                    refresh_rows(s);
                }),
                Err(e) => me.settings_failed(e, "Couldn't save the signature."),
            },
        );
    }

    /// Adds or updates a label on the selected inbox.
    pub fn label_add(&self, name: &str, color: &str) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            self.update(|s| s.view.settings_error = "Enter a label name.".to_owned());
            return;
        }
        let Some(inbox) = self.read(|s| s.inbox_id()) else {
            return;
        };
        let body = serde_json::json!({ "name": name, "color": color });
        let key = inbox.clone();
        self.send_request(
            "PUT",
            format!("/inboxes/{}/labels", enc(&inbox)),
            Some(body),
            move |me, result| match result {
                Ok(_) => me.fetch_labels(key),
                Err(e) => me.settings_failed(e, "Couldn't save the label."),
            },
        );
    }

    /// Deletes a label from the selected inbox. The filter is cleared if it was this label.
    pub fn label_delete(&self, name: &str) {
        let Some(inbox) = self.read(|s| s.inbox_id()) else {
            return;
        };
        let body = serde_json::json!({ "name": name });
        let key = inbox.clone();
        let deleted = name.to_owned();
        self.send_request(
            "DELETE",
            format!("/inboxes/{}/labels", enc(&inbox)),
            Some(body),
            move |me, result| match result {
                Ok(_) => {
                    me.update(|s| {
                        if s.label_filter.as_deref() == Some(deleted.as_str()) {
                            s.label_filter = None;
                        }
                    });
                    me.fetch_labels(key);
                    me.load_threads();
                }
                Err(e) => me.settings_failed(e, "Couldn't delete the label."),
            },
        );
    }

    /// Blocks a sender pattern on the selected inbox.
    pub fn block_add(&self, pattern: &str) {
        let pattern = pattern.trim().to_owned();
        if pattern.is_empty() {
            self.update(|s| {
                s.view.settings_error = "Enter an address or pattern to block.".to_owned()
            });
            return;
        }
        self.block_change("POST", &pattern);
    }

    /// Removes a blocked pattern from the selected inbox.
    pub fn block_delete(&self, pattern: &str) {
        self.block_change("DELETE", pattern);
    }

    fn block_change(&self, method: &str, pattern: &str) {
        let Some(inbox) = self.read(|s| s.inbox_id()) else {
            return;
        };
        let body = serde_json::json!({ "pattern": pattern });
        let key = inbox.clone();
        self.send_request(
            method,
            format!("/inboxes/{}/blocklist", enc(&inbox)),
            Some(body),
            move |me, result| match result {
                Ok(_) => me.fetch_blocks(key),
                Err(e) => me.settings_failed(e, "Couldn't change the block list."),
            },
        );
    }

    fn settings_failed(&self, e: MailError, fallback: &str) {
        let message = or_default_text(e.message, fallback);
        self.update(|s| {
            s.view.settings_saving = false;
            s.view.settings_error = message;
        });
    }

    fn fetch_labels(&self, inbox: String) {
        let key = inbox.clone();
        self.send_request(
            "GET",
            format!("/inboxes/{}/labels", enc(&inbox)),
            None,
            move |me, result| {
                let parsed = result.and_then(parse::<LabelsResponse>);
                me.update(|s| {
                    if s.inbox_id().as_deref() != Some(key.as_str()) {
                        return;
                    }
                    if let Ok(response) = parsed {
                        s.labels = response.labels;
                    }
                    refresh_rows(s);
                });
            },
        );
    }

    fn fetch_blocks(&self, inbox: String) {
        let key = inbox.clone();
        self.send_request(
            "GET",
            format!("/inboxes/{}/blocklist", enc(&inbox)),
            None,
            move |me, result| {
                let parsed = result.and_then(parse::<BlocksResponse>);
                me.update(|s| {
                    if s.inbox_id().as_deref() != Some(key.as_str()) {
                        return;
                    }
                    if let Ok(response) = parsed {
                        s.blocks = response.patterns;
                    }
                    refresh_rows(s);
                });
            },
        );
    }

    fn fetch_signature(&self, inbox: String) {
        let key = inbox.clone();
        self.send_request(
            "GET",
            format!("/inboxes/{}/signature", enc(&inbox)),
            None,
            move |me, result| {
                let parsed = result.and_then(parse::<SignatureResponse>);
                me.update(|s| {
                    if let Ok(response) = parsed {
                        s.signatures.insert(key, response.signature.text);
                    }
                    refresh_rows(s);
                });
            },
        );
    }

    // --- Promote a catch-all address, original download, notices --------------------------------------------------

    /// Opens the dialog that gives a catch-all address its own inbox.
    pub fn promote_requested(&self, address: &str) {
        self.update(|s| {
            s.view.promote_open = true;
            s.view.promote_address = address.trim().to_owned();
            s.view.promote_name.clear();
            s.view.promote_error.clear();
        });
    }

    pub fn promote_closed(&self) {
        self.update(|s| {
            s.view.promote_open = false;
            s.view.promote_name.clear();
            s.view.promote_error.clear();
        });
    }

    /// Gives an address that the open conversation was delivered to its own inbox, through the registry. An address
    /// the conversation was not delivered to is refused without a request. The name is kept in the dialog, but the
    /// server's promote route takes only the address. On success the dialog closes, the inboxes reload, and the same
    /// inbox stays selected.
    pub fn promote_submit(&self, address: &str, name: &str) {
        let address = address.trim().to_ascii_lowercase();
        let display_name_text = name.trim().to_owned();
        let started = self.update(|s| {
            s.view.promote_address = address.clone();
            s.view.promote_name = name.trim().to_owned();
            if s.view.promoting {
                return false;
            }
            let delivered = s.thread.iter().any(|m| {
                m.delivered_to
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(&address))
            });
            if !delivered {
                s.view.promote_error =
                    "That address isn't one this conversation was delivered to.".to_owned();
                return false;
            }
            if !is_plausible_address(&address) {
                s.view.promote_error = "Enter a valid email address.".to_owned();
                return false;
            }
            s.view.promote_error.clear();
            s.view.promoting = true;
            s.reselect = s.inbox_id();
            true
        });
        if !started {
            return;
        }
        self.send_request(
            "POST",
            "/registry/promote".to_owned(),
            Some(promote_body(&address, &display_name_text)),
            move |me, result| me.on_promoted(result),
        );
    }

    fn on_promoted(&self, result: Result<Value, MailError>) {
        match result {
            Ok(_) => {
                self.update(|s| {
                    s.view.promoting = false;
                    s.view.promote_open = false;
                    s.view.promote_error.clear();
                    s.view.promote_name.clear();
                    s.view.notice = "That address has its own inbox now.".to_owned();
                });
                self.load();
            }
            Err(e) => {
                let message = promote_error_text(&e);
                self.update(|s| {
                    s.view.promoting = false;
                    s.view.promote_error = message;
                    s.reselect = None;
                });
            }
        }
    }

    /// Downloads the original message, the raw MIME, as an .eml file. `done` gets a safe file name and the bytes.
    pub fn original_download(&self, message_id: &str, done: DownloadDone) {
        let (inbox, name) = self.read(|s| {
            let inbox = s.inbox_id().unwrap_or_default();
            let subject = s
                .thread
                .iter()
                .find(|m| m.id == message_id)
                .map(|m| m.subject.clone())
                .unwrap_or_default();
            (inbox, safe_eml_name(&subject))
        });
        let path = format!("/inboxes/{}/messages/{}/raw", enc(&inbox), enc(message_id));
        self.transport.download(
            &path,
            Box::new(move |result| done(result.map(|bytes| (name, bytes)))),
        );
    }

    /// Shows a notice from the app, for example when a file can't be opened.
    pub fn notify(&self, text: &str) {
        self.notice(text.to_owned());
    }

    /// Fetches the open conversation again. What is on screen stays until the reply arrives. The compose dialog and any
    /// draft reply are not touched.
    fn refetch_open_thread(&self) {
        let target = self.update(|s| {
            let open = s.view.thread_id.clone();
            if open.is_empty() {
                return None;
            }
            let inbox = match s.inbox_id() {
                Some(inbox) => inbox,
                None => return None,
            };
            s.thread_gen += 1;
            Some((s.thread_gen, inbox, open))
        });
        let Some((generation, inbox, thread)) = target else {
            return;
        };
        let path = format!("/inboxes/{}/threads/{}", enc(&inbox), enc(&thread));
        self.send_request("GET", path, None, move |me, result| {
            me.on_thread(generation, result);
        });
    }

    // --- Create inbox ---------------------------------------------------------------------------------------------

    pub fn create_new(&self) {
        self.update(|s| {
            if !s.view.can_create {
                return;
            }
            s.view.create_open = true;
            s.view.create_address.clear();
            s.view.create_name.clear();
            s.view.create_error.clear();
        });
    }

    pub fn create_closed(&self) {
        self.update(|s| {
            s.view.create_open = false;
            s.view.create_address.clear();
            s.view.create_name.clear();
            s.view.create_error.clear();
        });
    }

    /// Creates a named inbox for `address` through the personal registry.
    pub fn create_submit(&self, address: &str, name: &str) {
        let body = self.update(|s| {
            s.view.create_address = address.trim().to_owned();
            s.view.create_name = name.trim().to_owned();
            if !s.view.can_create || s.view.creating {
                return None;
            }
            if !is_plausible_address(&s.view.create_address) {
                s.view.create_error = "Enter a valid email address.".to_owned();
                return None;
            }
            s.view.create_error.clear();
            s.view.creating = true;
            let mut body = serde_json::json!({ "address": s.view.create_address });
            if !s.view.create_name.is_empty() {
                body["displayName"] = Value::String(s.view.create_name.clone());
            }
            Some(body)
        });
        if let Some(body) = body {
            self.send_request("POST", "/registry".to_owned(), Some(body), |me, result| {
                me.on_created(result);
            });
        }
    }

    fn on_created(&self, result: Result<Value, MailError>) {
        match result {
            Ok(_) => {
                self.update(|s| {
                    s.view.creating = false;
                    s.view.create_open = false;
                    s.view.create_address.clear();
                    s.view.create_name.clear();
                    s.view.create_error.clear();
                    s.view.notice = "Inbox created.".to_owned();
                });
                self.load();
            }
            Err(e) => {
                let message = create_error_text(&e);
                self.update(|s| {
                    s.view.creating = false;
                    s.view.create_error = message;
                });
            }
        }
    }

    // --- Delete inbox ---------------------------------------------------------------------------------------------

    /// Asks the user to confirm removing the selected inbox.
    pub fn delete_inbox(&self) {
        self.update(|s| {
            if s.view.can_create && !s.inboxes.is_empty() {
                s.view.confirm_delete_open = true;
            }
        });
    }

    pub fn delete_cancelled(&self) {
        self.update(|s| s.view.confirm_delete_open = false);
    }

    /// Removes the selected inbox's registry row. Its stored mail is not touched.
    pub fn delete_confirmed(&self) {
        let target = self.update(|s| {
            s.view.confirm_delete_open = false;
            if !s.view.can_create {
                return None;
            }
            s.inbox_id()
        });
        let Some(inbox) = target else {
            return;
        };
        self.send_request(
            "DELETE",
            format!("/registry?id={}", enc(&inbox)),
            None,
            |me, result| match result {
                Ok(_) => {
                    me.update(|s| {
                        s.selected = 0;
                        close_thread(s);
                        s.view.notice = "Inbox removed. Its mail stays on the server.".to_owned();
                    });
                    me.load();
                }
                Err(e) => me.notice(format!(
                    "Couldn't remove the inbox: {}",
                    or_default_text(e.message, "unknown error")
                )),
            },
        );
    }

    pub fn notice_dismissed(&self) {
        self.update(|s| s.view.notice.clear());
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Helpers (pure, no lock)
// ---------------------------------------------------------------------------------------------------------------------

/// Clamps a byte offset to the body and moves it down to a char boundary.
fn clamp_boundary(body: &str, pos: usize) -> usize {
    let mut p = pos.min(body.len());
    while !body.is_char_boundary(p) {
        p -= 1;
    }
    p
}

/// Applies a formatting `kind` to the selection in `body`. Offsets are UTF-8 byte offsets. They are clamped to the body
/// and moved down to a char boundary, so no input panics. Returns the new body and the new anchor and cursor.
///
/// - `bold` and `italic` wrap the selection, or insert an empty pair when there is no selection.
/// - `link` makes `[text](https://)`. The selection is the URL, so the user can type it over `https://`.
/// - `list` puts `- ` before each line the selection touches.
/// - any other kind returns the body unchanged.
pub fn format_selection(
    body: &str,
    kind: &str,
    anchor: usize,
    cursor: usize,
) -> (String, usize, usize) {
    let anchor = clamp_boundary(body, anchor);
    let cursor = clamp_boundary(body, cursor);
    let lo = anchor.min(cursor);
    let hi = anchor.max(cursor);
    match kind {
        "bold" => wrap_selection(body, lo, hi, "**"),
        "italic" => wrap_selection(body, lo, hi, "*"),
        "link" => {
            let text = if lo < hi { &body[lo..hi] } else { "link text" };
            let new = format!("{}[{}](https://){}", &body[..lo], text, &body[hi..]);
            let url_start = lo + 1 + text.len() + 2;
            (new, url_start, url_start + "https://".len())
        }
        "list" => format_list_selection(body, lo, hi),
        _ => (body.to_owned(), anchor, cursor),
    }
}

/// Wraps `lo..hi` in `marker`. With no selection, inserts a pair of markers and puts the cursor between them.
fn wrap_selection(body: &str, lo: usize, hi: usize, marker: &str) -> (String, usize, usize) {
    let m = marker.len();
    if lo < hi {
        let new = format!(
            "{}{marker}{}{marker}{}",
            &body[..lo],
            &body[lo..hi],
            &body[hi..]
        );
        (new, lo + m, hi + m)
    } else {
        let new = format!("{}{marker}{marker}{}", &body[..lo], &body[lo..]);
        (new, lo + m, lo + m)
    }
}

/// Prefixes each line the selection touches with `- `. The line containing `lo` is always included. A line that
/// starts exactly at `hi` is left out when there is a selection. Returns the start of the first changed line and the
/// end of the last changed line, in the new text.
fn format_list_selection(body: &str, lo: usize, hi: usize) -> (String, usize, usize) {
    let s0 = body[..lo].rfind('\n').map_or(0, |i| i + 1);
    let mut starts = vec![s0];
    if hi > lo {
        for (i, c) in body.char_indices() {
            if c == '\n' {
                let next = i + 1;
                if next > lo && next < hi {
                    starts.push(next);
                }
            }
        }
    }
    let mut out = String::with_capacity(body.len() + 2 * starts.len());
    let mut last = 0;
    for &start in &starts {
        out.push_str(&body[last..start]);
        out.push_str("- ");
        last = start;
    }
    out.push_str(&body[last..]);
    let last_start = *starts.last().unwrap_or(&0);
    let last_end = body[last_start..]
        .find('\n')
        .map_or(body.len(), |i| last_start + i);
    (out, s0, last_end + 2 * starts.len())
}

#[derive(Deserialize)]
struct ContactsResponse {
    contacts: Vec<ContactRecord>,
}

/// `{ address, name, saved }` from `GET /inboxes/:id/contacts`. `saved` is false for a suggestion from mail.
#[derive(Deserialize)]
struct ContactRecord {
    address: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    saved: bool,
}

#[derive(Deserialize)]
struct InviteResponse {
    invite: InviteRecord,
}

/// The parsed invitation from `GET /inboxes/:id/messages/:msgId/invite`, with the caller's own status.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InviteRecord {
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    organizer: Option<InviteAddressRecord>,
    #[serde(default)]
    attendees: Vec<InviteAddressRecord>,
    #[serde(default)]
    start: Option<InviteTimeRecord>,
    #[serde(default)]
    end: Option<InviteTimeRecord>,
    #[serde(default)]
    rrule: Option<String>,
    /// `ACCEPTED`, `TENTATIVE`, `DECLINED`, or null.
    #[serde(default)]
    my_status: Option<String>,
    #[serde(default)]
    invited_via_send_as: bool,
}

#[derive(Deserialize)]
struct InviteAddressRecord {
    address: String,
    #[serde(default)]
    name: Option<String>,
}

/// `InviteTime` in `calendar/index.ts`. The server gives the value as it is, and the app formats any instant.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum InviteTimeRecord {
    Utc {
        utc: String,
    },
    Tzid {
        utc: String,
        #[allow(dead_code)]
        local: String,
    },
    UnresolvedTzid {
        tzid: String,
        local: String,
    },
    Floating {
        local: String,
    },
    Date {
        date: String,
    },
}

fn contact_row(record: ContactRecord) -> MailContactRow {
    MailContactRow {
        address: record.address,
        name: record.name,
        saved: record.saved,
    }
}

fn contact_error_text(e: &MailError) -> String {
    match e.status {
        Some(400) => "Enter a valid email address.".to_owned(),
        _ => or_default_text(e.message.clone(), "Couldn't save the contact."),
    }
}

/// The note for a failed reply, and whether the reply can't be tried again.
fn rsvp_error_text(e: &MailError) -> (String, bool) {
    match e.code.as_deref() {
        Some("sending_unavailable") => (SEND_NEEDS_PAID.to_owned(), true),
        Some("cancel_not_replyable") => (
            "This invitation was cancelled, so it can't be answered.".to_owned(),
            true,
        ),
        Some("reply_not_replyable") => (
            "This message is a reply, so it can't be answered.".to_owned(),
            true,
        ),
        Some("not_invited") => ("This inbox isn't invited to the event.".to_owned(), true),
        Some("missing_organizer" | "invalid_invite") => {
            ("This invitation can't be answered.".to_owned(), false)
        }
        Some("send_failed") => (
            "The reply didn't reach everyone. Try again.".to_owned(),
            false,
        ),
        _ if e.status == Some(402) => (SEND_NEEDS_PAID.to_owned(), true),
        _ => (
            or_default_text(e.message.clone(), "Couldn't send the reply."),
            false,
        ),
    }
}

fn event_error_text(e: &MailError) -> String {
    match e.code.as_deref() {
        Some("invalid_dates") => "The end must be after the start.".to_owned(),
        Some("invalid_address") => "One of the addresses isn't valid.".to_owned(),
        Some("missing_organizer" | "invalid_input") => "The event details aren't valid.".to_owned(),
        Some("send_failed") => "The invitation didn't reach everyone. Try again.".to_owned(),
        Some("sending_unavailable") => SEND_NEEDS_PAID.to_owned(),
        _ if e.status == Some(402) => SEND_NEEDS_PAID.to_owned(),
        _ => or_default_text(e.message.clone(), "Couldn't send the invitation."),
    }
}

fn field_text(data: &MailComposeData, field: &str) -> String {
    match field {
        "to" => data.to.clone(),
        "cc" => data.cc.clone(),
        "bcc" => data.bcc.clone(),
        _ => String::new(),
    }
}

/// Byte ranges of the entries in a recipient list. A separator (`,`, `;` or a newline) inside double quotes does not
/// split an entry, so `"Doe, Jane" <j@x.test>` is one entry.
fn entry_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' | ';' | '\n' if !quoted => {
                ranges.push((start, i));
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    ranges.push((start, text.len()));
    ranges
}

/// The unfinished entry at the end of a recipient list, trimmed.
fn last_entry(text: &str) -> &str {
    let (start, end) = entry_ranges(text).last().copied().unwrap_or((0, 0));
    text[start..end].trim()
}

/// Replaces only the unfinished entry at the end with `address`. Every entry before it is kept as it is.
fn replace_last_entry(text: &str, address: &str) -> String {
    let (start, end) = entry_ranges(text).last().copied().unwrap_or((0, 0));
    let entry = &text[start..end];
    let lead = entry.len() - entry.trim_start().len();
    format!("{}{}", &text[..start + lead], address)
}

/// Epoch milliseconds as `YYYY-MM-DDTHH:MM:SSZ`, for the invite API.
fn iso_utc(ms: f64) -> String {
    let secs = (ms / 1000.0).floor() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn digits(text: &str, start: usize, end: usize) -> Option<i64> {
    text.get(start..end)?.parse::<i64>().ok()
}

/// Parses `YYYY-MM-DDTHH:MM:SS` (with `T` or a space, and an optional `Z` or fraction) as UTC epoch milliseconds.
fn parse_iso_utc(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || (bytes[10] != b'T' && bytes[10] != b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = digits(text, 0, 4)?;
    let month = digits(text, 5, 7)?;
    let day = digits(text, 8, 10)?;
    let hour = digits(text, 11, 13)?;
    let minute = digits(text, 14, 16)?;
    let second = digits(text, 17, 19)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some(((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1000) as f64)
}

/// (year, month, day) to days since 1970-01-01. The inverse of `civil_from_days`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// One invite time as the card shows it. UTC instants go through the app's `format_time`. Every other kind is shown
/// as the server gives it: a floating or all-day value has no zone, and an unresolved zone is named as it is.
fn time_text(time: &InviteTimeRecord, format_time: &dyn Fn(f64) -> String) -> String {
    match time {
        InviteTimeRecord::Utc { utc } | InviteTimeRecord::Tzid { utc, .. } => {
            match parse_iso_utc(utc) {
                Some(ms) => format_time(ms),
                None => utc.clone(),
            }
        }
        InviteTimeRecord::UnresolvedTzid { tzid, local } => format!("{local} ({tzid})"),
        InviteTimeRecord::Floating { local } => local.clone(),
        InviteTimeRecord::Date { date } => date.clone(),
    }
}

fn address_text(address: &InviteAddressRecord) -> String {
    match address.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => address.address.clone(),
    }
}

/// The card for a parsed invitation. `can_reply` needs sending, a REQUEST or other non-reply method, and an invited
/// address.
fn invite_view(
    record: &InviteRecord,
    message_id: &str,
    can_send: bool,
    format_time: &dyn Fn(f64) -> String,
) -> MailInviteData {
    let method = record.method.as_deref().unwrap_or("");
    let cancelled = method.eq_ignore_ascii_case("CANCEL");
    let replyable = !cancelled && !method.eq_ignore_ascii_case("REPLY");
    let when = match (&record.start, &record.end) {
        (Some(start), Some(end)) => format!(
            "{} – {}",
            time_text(start, format_time),
            time_text(end, format_time)
        ),
        (Some(start), None) => time_text(start, format_time),
        _ => String::new(),
    };
    let status = match record.my_status.as_deref() {
        Some("ACCEPTED") => "accepted",
        Some("TENTATIVE") => "tentative",
        Some("DECLINED") => "declined",
        _ => "",
    };
    MailInviteData {
        message_id: message_id.to_owned(),
        title: record.summary.clone().unwrap_or_default(),
        when,
        location: record.location.clone().unwrap_or_default(),
        description: record.description.clone().unwrap_or_default(),
        organizer: record
            .organizer
            .as_ref()
            .map(address_text)
            .unwrap_or_default(),
        attendees: record
            .attendees
            .iter()
            .map(address_text)
            .collect::<Vec<_>>()
            .join(", "),
        recurrence: record.rrule.clone().unwrap_or_default(),
        status: status.to_owned(),
        cancelled,
        can_reply: can_send && replyable && record.invited_via_send_as,
        note: String::new(),
        sending: false,
    }
}

/// Clears what belongs to one inbox: suggestions, contacts, the event form and the invitation card.
fn clear_inbox_scoped(s: &mut State) {
    s.suggest_gen += 1;
    s.contacts_gen += 1;
    s.invite_gen += 1;
    s.typed = None;
    s.view.suggestions.clear();
    s.view.suggestions_field.clear();
    s.view.contacts_open = false;
    s.view.contacts.clear();
    s.view.contacts_search.clear();
    s.view.contacts_error.clear();
    s.view.event_open = false;
    s.view.event = MailEventDraft::default();
    s.view.invite = MailInviteData::default();
}

impl State {
    fn blank(can_create: bool) -> State {
        State {
            view: MailView {
                state: "loading".to_owned(),
                can_create,
                ..Default::default()
            },
            inboxes: Vec::new(),
            selected: 0,
            folder: SystemFolder::Inbox,
            label_filter: None,
            load_gen: 0,
            list_gen: 0,
            thread_gen: 0,
            thread: Vec::new(),
            session: Session::default(),
            drafts: Vec::new(),
            next_before: None,
            labels: Vec::new(),
            blocks: Vec::new(),
            signatures: BTreeMap::new(),
            seen: Vec::new(),
            senders: Vec::new(),
            stale: None,
            suggest_gen: 0,
            contacts_gen: 0,
            invite_gen: 0,
            typed: None,
            reselect: None,
        }
    }
}

/// The sentinel address of Personal's catch-all inbox. It is never offered as a sender.
const CATCHALL_ADDRESS: &str = "*";

/// One address the user can send from: an inbox's own address, or one of its send-as aliases.
#[derive(Debug, Clone, PartialEq)]
struct SenderOption {
    id: String,
    address: Address,
}

/// The From choices, flattened. Each inbox contributes its send-as list, or its own address when it has none.
/// Duplicates and the catch-all sentinel are left out.
fn build_senders(inboxes: &[InboxSummary]) -> Vec<SenderOption> {
    let mut out: Vec<SenderOption> = Vec::new();
    for inbox in inboxes {
        let candidates = if inbox.send_as.is_empty() {
            vec![inbox.address.clone()]
        } else {
            inbox.send_as.clone()
        };
        for address in candidates {
            let usable = !address.address.trim().is_empty() && address.address != CATCHALL_ADDRESS;
            let duplicate = out
                .iter()
                .any(|o| o.address.address.eq_ignore_ascii_case(&address.address));
            if usable && !duplicate {
                out.push(SenderOption {
                    id: inbox.id.clone(),
                    address,
                });
            }
        }
    }
    out
}

/// The From index to use: the first sender matching one of `prefer`, in order. Otherwise the first sender of the
/// selected inbox, or 0.
fn default_sender(s: &State, prefer: &[Address]) -> i32 {
    for wanted in prefer {
        if let Some(index) = s
            .senders
            .iter()
            .position(|o| o.address.address.eq_ignore_ascii_case(&wanted.address))
        {
            return index as i32;
        }
    }
    let selected = s.inbox_id();
    s.senders
        .iter()
        .position(|o| Some(&o.id) == selected.as_ref())
        .unwrap_or(0) as i32
}

/// Checks whether a save or send to `target` may run. Returns the inbox that holds an old copy to remove afterwards,
/// if the draft is moving. Attachments can't move: the server only accepts them from the inbox they belong to.
fn move_source(s: &State, target: &str) -> Result<Option<String>, String> {
    if s.stale.is_some() {
        return Err(
            "The draft's old copy is still being removed. Try again in a moment.".to_owned(),
        );
    }
    if !s.session.attachments.is_empty()
        && let Some(owner) = s.session.att_inbox.as_deref()
        && owner != target
    {
        return Err(format!(
            "Attachments can't move to another inbox. Remove them, or choose a From address in {}.",
            inbox_label(s, owner)
        ));
    }
    match s.session.draft_inbox.as_deref() {
        Some(old) if old != target => Ok(Some(old.to_owned())),
        _ => Ok(None),
    }
}

fn inbox_label(s: &State, id: &str) -> String {
    s.inboxes
        .iter()
        .find(|i| i.id == id)
        .map(|i| display_name(&i.address))
        .unwrap_or_else(|| "another inbox".to_owned())
}

/// What follows a saved draft copy.
#[derive(Debug, Clone, Copy)]
enum After {
    /// A save or schedule. `Some` when it schedules, holding the previous schedule to restore on failure.
    Save(Option<Option<f64>>),
    /// A send by draft id.
    Send,
}

/// The notice for a send's warning code from the server.
fn warning_text(code: &str) -> String {
    match code {
        "saved_to_sent_failed" => "Sent, but the copy in Sent couldn't be saved.".to_owned(),
        "draft_lease_lost" => "Sent, but the draft changed while it was being sent.".to_owned(),
        other => format!("Sent, with a warning: {other}"),
    }
}

/// The message for a server error code from the send route.
fn outbound_error_text(code: &str) -> Option<String> {
    Some(match code {
        "too_many_recipients" => {
            format!("A message can go to at most {MAX_RECIPIENTS} recipients.")
        }
        "subject_too_long" => format!("The subject can be at most {MAX_SUBJECT_CHARS} characters."),
        "too_many_attachments" => {
            format!("A message can have at most {MAX_ATTACHMENTS} attachments.")
        }
        "message_too_large" => {
            "The attachments are too large to send. Together they must fit within 18 MB.".to_owned()
        }
        "invalid_attachment" | "missing_attachment" => {
            "An attachment is no longer available. Remove it and attach it again.".to_owned()
        }
        "from_not_allowed" => "This inbox can't send as that address.".to_owned(),
        "delivery_failed" => "Some recipients weren't reached. Try again.".to_owned(),
        _ => return None,
    })
}

/// The message for a Cloudflare `E_*` code, as a failed recipient reports it in `failed[].error`. An unknown `E_` code
/// is named. Anything else gives None.
fn delivery_error_text(code: &str) -> Option<String> {
    if !code.starts_with("E_") {
        return None;
    }
    Some(match code {
        "E_RECIPIENT_PLAN_RESTRICTED" => {
            "This account needs Workers Paid to send to that recipient.".to_owned()
        }
        "E_SENDER_DOMAIN_NOT_CONFIGURED" => {
            "The sending domain still has to be set up for sending in Cloudflare.".to_owned()
        }
        "E_SENDER_NOT_VERIFIED" => {
            "The sender address hasn't been verified for sending in Cloudflare.".to_owned()
        }
        "E_RECIPIENT_NOT_ALLOWED" => {
            "Cloudflare doesn't allow sending to that recipient.".to_owned()
        }
        "E_RECIPIENT_SUPPRESSED" => "That recipient has opted out of mail.".to_owned(),
        "E_TOO_MANY_RECIPIENTS" => {
            format!("A message can go to at most {MAX_RECIPIENTS} recipients.")
        }
        "E_CONTENT_TOO_LARGE" => "The message is too large to send.".to_owned(),
        other => format!("Cloudflare refused the message ({other})."),
    })
}

/// The first `error` of the failed recipients in the send error body (`failed: [{ address, error }]`).
fn first_failed_code(e: &MailError) -> Option<String> {
    e.details
        .as_ref()?
        .get("failed")?
        .as_array()?
        .iter()
        .find_map(|failure| failure.get("error")?.as_str().map(str::to_owned))
}

/// The error for a send by draft id. A partial send keeps the draft, which the server retries.
fn send_by_draft_error(e: &MailError) -> String {
    match e.code.as_deref() {
        Some("send_failed") => {
            match first_failed_code(e).and_then(|code| delivery_error_text(&code)) {
                Some(text) => format!("{text} The draft is kept and will be retried."),
                None => "Some recipients weren't reached. The draft is kept and will be retried."
                    .to_owned(),
            }
        }
        Some("draft_not_found") => "This draft was already sent or deleted.".to_owned(),
        Some("send_retries_exhausted") => {
            "This draft failed too many times and can't be sent again.".to_owned()
        }
        Some("send_in_progress") => "This draft is already being sent.".to_owned(),
        _ => send_error_text(e),
    }
}

/// The body for the promote route. The display name is sent only when one is given.
fn promote_body(address: &str, name: &str) -> Value {
    let mut body = serde_json::json!({ "address": address });
    if !name.is_empty() {
        body["displayName"] = Value::String(name.to_owned());
    }
    body
}

/// Checks the message against the Cloudflare limits: at most 50 different recipients across To, Cc and Bcc, a subject
/// of at most 998 characters, at most 32 attachments, and a raw total of 18 MB, which fits 25 MB once base64 encoded.
fn check_message_limits(data: &MailComposeData, session: &Session) -> Result<(), String> {
    let mut distinct: Vec<String> = Vec::new();
    let recipients = parse_recipients(&data.to)
        .into_iter()
        .chain(parse_recipients(&data.cc))
        .chain(parse_recipients(&data.bcc));
    for address in recipients {
        let key = address.address.to_ascii_lowercase();
        if !distinct.contains(&key) {
            distinct.push(key);
        }
    }
    if distinct.len() > MAX_RECIPIENTS {
        return Err(format!(
            "A message can go to at most {MAX_RECIPIENTS} recipients."
        ));
    }
    if data.subject.chars().count() > MAX_SUBJECT_CHARS {
        return Err(format!(
            "The subject can be at most {MAX_SUBJECT_CHARS} characters."
        ));
    }
    if session.attachments.len() > MAX_ATTACHMENTS {
        return Err(format!(
            "A message can have at most {MAX_ATTACHMENTS} attachments."
        ));
    }
    let total: u64 = session.attachments.iter().map(|a| a.size).sum();
    if total > MAX_ATTACHMENT_BYTES {
        return Err("The attachments together can't exceed 18 MB.".to_owned());
    }
    Ok(())
}

/// A file name for the original message: letters, digits, spaces, dashes and underscores of the subject, at most 80
/// characters, with .eml added. A subject with nothing usable gives "message.eml".
fn safe_eml_name(subject: &str) -> String {
    let cleaned: String = subject
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .take(80)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "message.eml".to_owned()
    } else {
        format!("{trimmed}.eml")
    }
}

fn promote_error_text(e: &MailError) -> String {
    match e.code.as_deref() {
        Some("domain_not_configured") => "That domain isn't set up on this server.".to_owned(),
        Some("address_exists") => "That address already has an inbox.".to_owned(),
        _ if e.status == Some(400) => "That address can't be used.".to_owned(),
        _ => or_default_text(e.message.clone(), "Couldn't give the address an inbox."),
    }
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, MailError> {
    serde_json::from_value(value)
        .map_err(|_| MailError::new(None, None, "Unexpected response from the server."))
}

fn or_default_text(message: String, fallback: &str) -> String {
    if message.trim().is_empty() {
        fallback.to_owned()
    } else {
        message
    }
}

/// Percent-encodes a path segment or query value.
fn enc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Starts a new compose session. Its generation is one more than the last, so late uploads are recognised.
fn reset_session(s: &mut State) {
    let generation = s.session.generation + 1;
    s.session = Session {
        generation,
        ..Default::default()
    };
}

fn close_thread(s: &mut State) {
    s.thread_gen += 1;
    s.invite_gen += 1;
    s.view.invite = MailInviteData::default();
    s.thread.clear();
    s.view.thread_id.clear();
    s.view.thread_subject.clear();
    s.view.messages.clear();
    s.view.thread_loading = false;
    refresh_rows(s);
}

/// Opens a saved draft in compose. Its id, threading headers, attachments and schedule carry over to the session. A
/// reopened draft gets no signature.
fn open_draft(s: &mut State, draft: DraftRecord) {
    let selected = s.inbox_id();
    let fallback = default_sender(s, &[]);
    let from_index = s
        .senders
        .iter()
        .position(|o| {
            Some(&o.id) == selected.as_ref()
                && o.address.address.eq_ignore_ascii_case(&draft.from.address)
        })
        .map_or(fallback, |i| i as i32);
    reset_session(s);
    s.session.draft_id = Some(draft.id.clone());
    s.session.saved = true;
    s.session.draft_inbox = selected.clone();
    s.session.att_inbox = selected;
    s.session.reply = Some(ReplyContext {
        in_reply_to: draft.in_reply_to.clone(),
        references: draft.references.clone(),
    });
    s.session.attachments = draft.attachments.clone();
    s.session.scheduled_at = draft.scheduled_at;
    s.session.sig_from = from_index;
    s.view.compose = MailComposeData {
        from_index,
        to: format_list(&draft.to),
        cc: format_list(&draft.cc),
        bcc: format_list(&draft.bcc),
        subject: draft.subject.clone(),
        body: draft.text_body.clone(),
        error: draft
            .send_error
            .as_ref()
            .map(|e| format!("The last send failed: {e}"))
            .unwrap_or_default(),
        sending: false,
    };
    s.view.compose_open = true;
    refresh_rows(s);
}

/// The rows for Drafts (no `scheduledAt`) or Scheduled (`scheduledAt` set).
fn draft_rows(drafts: &[DraftRecord], scheduled: bool) -> Vec<MailThreadRow> {
    drafts
        .iter()
        .filter(|d| d.scheduled_at.is_some() == scheduled)
        .map(|d| MailThreadRow {
            id: d.id.clone(),
            sender: if d.to.is_empty() {
                "(no recipients)".to_owned()
            } else {
                d.to.iter().map(display_name).collect::<Vec<_>>().join(", ")
            },
            subject: d.subject.clone(),
            snippet: d
                .text_body
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .to_owned(),
            date: format_date(d.scheduled_at.unwrap_or(d.updated_at)),
            unread: false,
            count: 1,
            selected: false,
        })
        .collect()
}

/// Rebuilds the rows that mirror state: inboxes, folders, From choices, labels, the signature, the block list and the
/// compose attachments.
fn refresh_rows(s: &mut State) {
    let selected = s.selected;
    let folder = s.folder;
    s.view.inboxes = s
        .inboxes
        .iter()
        .enumerate()
        .map(|(index, inbox)| MailInboxRow {
            id: inbox.id.clone(),
            name: inbox
                .address
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| inbox.address.address.clone()),
            address: inbox.address.address.clone(),
            kind: inbox.kind.clone(),
            selected: index == selected,
        })
        .collect();
    s.view.folders = SystemFolder::ALL
        .iter()
        .map(|f| MailFolderRow {
            id: f.id().to_owned(),
            label: f.label().to_owned(),
            icon: f.icon().to_owned(),
            selected: *f == folder,
        })
        .collect();
    s.senders = build_senders(&s.inboxes);
    s.view.senders = s
        .senders
        .iter()
        .map(|o| MailSenderRow {
            inbox_id: o.id.clone(),
            address: o.address.address.clone(),
            name: display_name(&o.address),
        })
        .collect();
    s.view.has_more = s.next_before.is_some();
    let open = s.view.thread_id.clone();
    for t in s.view.threads.iter_mut() {
        t.selected = !open.is_empty() && t.id == open;
    }
    let all_applied = !s.thread.is_empty();
    s.view.labels = s
        .labels
        .iter()
        .map(|l| MailLabelRow {
            name: l.name.clone(),
            color: l.color.clone(),
            selected: s.label_filter.as_deref() == Some(l.name.as_str()),
            applied: all_applied && s.thread.iter().all(|m| m.labels.contains(&l.name)),
        })
        .collect();
    s.view.blocks = s.blocks.clone();
    s.view.signature_text = s
        .inbox_id()
        .and_then(|id| s.signatures.get(&id).cloned())
        .unwrap_or_default();
    s.view.compose_attachments = s
        .session
        .attachments
        .iter()
        .map(|a| MailAttachmentRow {
            id: a.id.clone(),
            message_id: String::new(),
            name: a.filename.clone(),
            size: format_size(a.size),
        })
        .collect();
    s.view.compose_uploading = s.session.uploads > 0;
}

fn sender_at(s: &State, index: i32) -> Option<SenderOption> {
    usize::try_from(index)
        .ok()
        .and_then(|i| s.senders.get(i))
        .cloned()
}

/// The signature block for the inbox at `index`, or `None` when it has no signature.
fn sender_signature(s: &State, index: i32) -> Option<String> {
    sender_at(s, index).and_then(|inbox| {
        s.signatures
            .get(&inbox.id)
            .and_then(|sig| signature_block(sig))
    })
}

/// The text appended to a body: a separator line and the signature. `None` when the signature is blank.
fn signature_block(signature: &str) -> Option<String> {
    if signature.trim().is_empty() {
        None
    } else {
        Some(format!("\n\n-- \n{}", signature.trim_end()))
    }
}

/// When the From changes, swaps the signature block, unless the user has edited it. An edited block is kept as it is
/// and no longer changes.
fn apply_from_change(s: &mut State, data: &mut MailComposeData) {
    if data.from_index == s.session.sig_from {
        return;
    }
    let new_from = data.from_index;
    if let Some(old) = s.session.sig_block.take()
        && data.body.ends_with(&old)
    {
        let cut = data.body.len() - old.len();
        let new_block = sender_signature(s, new_from);
        data.body = format!(
            "{}{}",
            &data.body[..cut],
            new_block.clone().unwrap_or_default()
        );
        s.session.sig_block = new_block;
    }
    s.session.sig_from = new_from;
}

fn display_name(address: &Address) -> String {
    match address.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => address.address.clone(),
    }
}

fn format_address(address: &Address) -> String {
    match address.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => format!("{name} <{}>", address.address),
        _ => address.address.clone(),
    }
}

fn format_list(list: &[Address]) -> String {
    list.iter()
        .map(format_address)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Splits a comma, semicolon or newline separated list. Each entry is `address` or `Name <address>`. Nothing is
/// validated here.
pub fn parse_recipients(text: &str) -> Vec<Address> {
    text.split([',', ';', '\n'])
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(parse_recipient)
        .collect()
}

fn parse_recipient(token: &str) -> Address {
    if let (Some(lt), Some(gt)) = (token.rfind('<'), token.rfind('>'))
        && lt < gt
    {
        let name = token[..lt].trim().trim_matches('"').trim();
        let address = token[lt + 1..gt].trim();
        return Address {
            name: (!name.is_empty()).then(|| name.to_owned()),
            address: address.to_owned(),
        };
    }
    Address {
        name: None,
        address: token.to_owned(),
    }
}

/// A plausible address: one `@`, a non-empty local part, and a dotted domain of letters, digits and hyphens.
pub fn is_plausible_address(address: &str) -> bool {
    if address.len() > 254 || address.chars().any(char::is_whitespace) {
        return false;
    }
    let Some((local, domain)) = address.rsplit_once('@') else {
        return false;
    };
    if local.is_empty() || local.len() > 64 || local.contains('@') {
        return false;
    }
    let labels: Vec<&str> = domain.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// At least one recipient, and every address plausible.
fn validate_recipients(data: &MailComposeData) -> Result<(), String> {
    let to = parse_recipients(&data.to);
    let cc = parse_recipients(&data.cc);
    let bcc = parse_recipients(&data.bcc);
    if to.len() + cc.len() + bcc.len() == 0 {
        return Err("Add at least one recipient.".to_owned());
    }
    for address in to.iter().chain(cc.iter()).chain(bcc.iter()) {
        if !is_plausible_address(&address.address) {
            return Err(format!(
                "\"{}\" isn't a valid email address.",
                address.address
            ));
        }
    }
    Ok(())
}

fn escape_char(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        other => out.push(other),
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        escape_char(c, &mut out);
    }
    out
}

/// Plain text as HTML: escaped, with line breaks kept. Used for the signature.
fn plain_html(text: &str) -> String {
    escape_html(text).replace('\n', "<br>\n")
}

/// Only these link targets are rendered.
fn allowed_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Renders the Markdown subset the compose body takes (paragraphs, `**bold**`, `*italic*`, `` `code` ``, `[text](url)`
/// for http, https and mailto, and `-`, `*` or `1.` lists) as HTML. Every text run is escaped, so the output holds only
/// the tags this function writes.
pub fn markdown_to_html(source: &str) -> String {
    enum Block {
        Paragraph(Vec<String>),
        List { ordered: bool, items: Vec<String> },
    }
    let mut blocks: Vec<Block> = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blocks.push(Block::Paragraph(Vec::new()));
            continue;
        }
        if let Some((ordered, item)) = list_item(trimmed) {
            match blocks.last_mut() {
                Some(Block::List {
                    ordered: current,
                    items,
                }) if *current == ordered => items.push(item.to_owned()),
                _ => blocks.push(Block::List {
                    ordered,
                    items: vec![item.to_owned()],
                }),
            }
            continue;
        }
        match blocks.last_mut() {
            Some(Block::Paragraph(lines)) => lines.push(trimmed.to_owned()),
            _ => blocks.push(Block::Paragraph(vec![trimmed.to_owned()])),
        }
    }

    let mut out = String::new();
    for block in blocks {
        match block {
            Block::Paragraph(lines) => {
                let lines: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
                if lines.is_empty() {
                    continue;
                }
                let inner: Vec<String> = lines.iter().map(|l| inline_html(l)).collect();
                out.push_str("<p>");
                out.push_str(&inner.join("<br>"));
                out.push_str("</p>");
            }
            Block::List { ordered, items } => {
                let tag = if ordered { "ol" } else { "ul" };
                out.push_str(&format!("<{tag}>"));
                for item in items {
                    out.push_str("<li>");
                    out.push_str(&inline_html(&item));
                    out.push_str("</li>");
                }
                out.push_str(&format!("</{tag}>"));
            }
        }
    }
    out
}

/// A list marker at the start of a line: `- x`, `* x`, or `12. x`. Returns whether it is ordered, and the item text.
fn list_item(line: &str) -> Option<(bool, &str)> {
    if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        return Some((false, rest));
    }
    let digits = line.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0
        && let Some(rest) = line[digits..].strip_prefix(". ")
    {
        return Some((true, rest));
    }
    None
}

/// Renders inline Markdown. Everything that is not a recognised marker is escaped text.
fn inline_html(src: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < src.len() {
        let rest = &src[i..];
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            out.push_str("<strong>");
            out.push_str(&inline_html(&after[..end]));
            out.push_str("</strong>");
            i += 2 + end + 2;
            continue;
        }
        if let Some(after) = rest.strip_prefix('*')
            && let Some(end) = after.find('*')
            && end > 0
            && !after.starts_with(' ')
        {
            out.push_str("<em>");
            out.push_str(&inline_html(&after[..end]));
            out.push_str("</em>");
            i += 1 + end + 1;
            continue;
        }
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            out.push_str("<code>");
            out.push_str(&escape_html(&after[..end]));
            out.push_str("</code>");
            i += 1 + end + 1;
            continue;
        }
        if rest.starts_with('[')
            && let Some((label, url, consumed)) = parse_link(rest)
        {
            let text = inline_html(label);
            if allowed_url(url) {
                out.push_str("<a href=\"");
                out.push_str(&escape_html(url));
                out.push_str("\" rel=\"noopener noreferrer\">");
                out.push_str(&text);
                out.push_str("</a>");
            } else {
                out.push_str(&text);
            }
            i += consumed;
            continue;
        }
        let Some(c) = rest.chars().next() else {
            break;
        };
        escape_char(c, &mut out);
        i += c.len_utf8();
    }
    out
}

/// `[label](url)` at the start of `rest`. Returns the label, the URL and the length consumed.
fn parse_link(rest: &str) -> Option<(&str, &str, usize)> {
    let close = rest.find(']')?;
    let label = &rest[1..close];
    let after_close = rest[close + 1..].strip_prefix('(')?;
    let end = after_close.find(')')?;
    let url = &after_close[..end];
    Some((label, url, close + 1 + 1 + end + 1))
}

/// The body for a send or a draft save. The Markdown source is the text part, and the rendered HTML is the HTML part.
/// Recipients are parsed without validation.
fn message_body(data: &MailComposeData, sender: &SenderOption, session: &Session) -> MessageBody {
    MessageBody {
        from: sender.address.clone(),
        to: parse_recipients(&data.to),
        cc: parse_recipients(&data.cc),
        bcc: parse_recipients(&data.bcc),
        subject: data.subject.clone(),
        html_body: markdown_to_html(&data.body),
        text_body: data.body.clone(),
        in_reply_to: session.reply.as_ref().and_then(|r| r.in_reply_to.clone()),
        references: session
            .reply
            .as_ref()
            .map(|r| r.references.clone())
            .unwrap_or_default(),
        attachments: session.attachments.clone(),
        scheduled_at: session.scheduled_at,
    }
}

/// Validates a message for sending. Returns the inbox id to send from and the body, with the attachments of the
/// session and no schedule.
fn build_send(
    data: &MailComposeData,
    sender: Option<&SenderOption>,
    session: &Session,
) -> Result<(String, MessageBody), String> {
    let sender = sender.ok_or_else(|| "Choose a sender.".to_owned())?;
    validate_recipients(data)?;
    check_message_limits(data, session)?;
    let mut body = message_body(data, sender, session);
    body.scheduled_at = None;
    Ok((sender.id.clone(), body))
}

fn send_error_text(e: &MailError) -> String {
    if e.status == Some(402) || e.code.as_deref() == Some("sending_unavailable") {
        return SEND_NEEDS_PAID.to_owned();
    }
    if let Some(text) = e.code.as_deref().and_then(outbound_error_text) {
        return text;
    }
    if let Some(text) = first_failed_code(e).and_then(|code| delivery_error_text(&code)) {
        return text;
    }
    or_default_text(e.message.clone(), "Couldn't send the message.")
}

fn create_error_text(e: &MailError) -> String {
    match e.code.as_deref() {
        Some("address_exists") => "An inbox already exists for that address.".to_owned(),
        Some("domain_not_configured") => "That domain isn't set up on this server.".to_owned(),
        _ => match e.status {
            Some(409) => "An inbox already exists for that address.".to_owned(),
            Some(400) => "That address can't be used.".to_owned(),
            _ => or_default_text(e.message.clone(), "Couldn't create the inbox."),
        },
    }
}

fn reply_context(message: &StoredMessage) -> ReplyContext {
    let mut references = message.references.clone();
    if !references.iter().any(|r| r == &message.message_id) {
        references.push(message.message_id.clone());
    }
    ReplyContext {
        in_reply_to: Some(message.message_id.clone()),
        references,
    }
}

fn prefixed(subject: &str, prefix: &str) -> String {
    let trimmed = subject.trim();
    if trimmed
        .to_ascii_lowercase()
        .starts_with(&prefix.to_ascii_lowercase())
    {
        trimmed.to_owned()
    } else {
        format!("{prefix} {trimmed}")
    }
}

fn quoted_text(message: &StoredMessage) -> String {
    let mut out = format!(
        "\n\nOn {}, {} wrote:\n",
        format_date(message.date),
        display_name(&message.from)
    );
    for line in body_text(message).lines() {
        out.push_str("> ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn forwarded_text(message: &StoredMessage) -> String {
    format!(
        "\n\n---------- Forwarded message ----------\nFrom: {}\nDate: {}\nSubject: {}\n\n{}",
        format_address(&message.from),
        format_date(message.date),
        message.subject,
        body_text(message)
    )
}

/// The text body, or the HTML body reduced to plain text, or the snippet when neither has content.
pub fn body_text(message: &StoredMessage) -> String {
    match message
        .text_body
        .as_deref()
        .filter(|t| !t.trim().is_empty())
    {
        Some(text) => text.to_owned(),
        None => match message.html_body.as_deref() {
            Some(html) if !html.trim().is_empty() => html_to_text(html),
            _ => message.snippet.clone(),
        },
    }
}

/// Formats a byte count as `"512 B"`, `"12 KB"` or `"1.5 MB"`.
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    }
}

fn message_row(message: &StoredMessage) -> MailMessageRow {
    MailMessageRow {
        id: message.id.clone(),
        sender: display_name(&message.from),
        address: message.from.address.clone(),
        recipients: message
            .to
            .iter()
            .map(display_name)
            .collect::<Vec<_>>()
            .join(", "),
        date: format_date(message.date),
        body: if message.processing.as_deref() == Some("pending")
            && body_text(message).trim().is_empty()
        {
            "Still processing…".to_owned()
        } else {
            body_text(message)
        },
        starred: message.starred,
        delivered_to: message.delivered_to.clone(),
        incomplete: message.processing.as_deref() == Some("failed"),
        attachments: message
            .attachments
            .iter()
            .map(|a| MailAttachmentRow {
                id: a.id.clone(),
                message_id: message.id.clone(),
                name: a.filename.clone(),
                size: format_size(a.size),
            })
            .collect(),
    }
}

fn thread_row(thread: &ThreadSummary) -> MailThreadRow {
    MailThreadRow {
        id: thread.thread_id.clone(),
        sender: thread
            .participants
            .first()
            .map(display_name)
            .unwrap_or_default(),
        subject: thread.subject.clone(),
        snippet: thread.snippet.clone(),
        date: format_date(thread.last_date),
        unread: thread.unread > 0,
        count: thread.count,
        selected: false,
    }
}

/// Search returns messages. This groups them into one row per thread, in the order they first appear.
fn threads_from_messages(messages: &[StoredMessage]) -> Vec<MailThreadRow> {
    let mut rows: Vec<MailThreadRow> = Vec::new();
    for m in messages {
        match rows.iter().position(|r| r.id == m.thread_id) {
            Some(index) => {
                rows[index].count += 1;
                rows[index].unread |= !m.read;
            }
            None => rows.push(MailThreadRow {
                id: m.thread_id.clone(),
                sender: display_name(&m.from),
                subject: m.subject.clone(),
                snippet: m.snippet.clone(),
                date: format_date(m.date),
                unread: !m.read,
                count: 1,
                selected: false,
            }),
        }
    }
    rows
}

/// Formats epoch milliseconds as `YYYY-MM-DD HH:MM` in UTC.
pub fn format_date(ms: f64) -> String {
    if !ms.is_finite() {
        return String::new();
    }
    let secs = (ms / 1000.0).floor() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// Days since 1970-01-01 to (year, month, day). Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// Reduces HTML to plain text. Drops `script`, `style`, `head` and comments, turns block tags into line breaks, and
/// decodes entities.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        push_text(&mut out, &rest[..lt]);
        let after = &rest[lt..];
        if after.starts_with("<!--") {
            rest = match after.find("-->") {
                Some(end) => &after[end + 3..],
                None => "",
            };
            continue;
        }
        let Some(gt) = after.find('>') else {
            // An unclosed tag is text.
            push_text(&mut out, after);
            rest = "";
            break;
        };
        let tag = &after[1..gt];
        rest = &after[gt + 1..];
        let closing = tag.starts_with('/');
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if !closing && matches!(name.as_str(), "script" | "style" | "head") {
            let close = format!("</{name}");
            let lower = rest.to_ascii_lowercase();
            rest = match lower.find(&close) {
                Some(pos) => match rest[pos..].find('>') {
                    Some(end) => &rest[pos + end + 1..],
                    None => "",
                },
                None => "",
            };
        } else if is_block_tag(&name) {
            out.push('\n');
        } else if matches!(name.as_str(), "td" | "th") {
            out.push(' ');
        }
    }
    push_text(&mut out, rest);

    let mut text = String::new();
    let mut blank_run = 0;
    for line in out.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            blank_run += 1;
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
            if blank_run > 0 {
                text.push('\n');
            }
        }
        blank_run = 0;
        text.push_str(&line);
    }
    text
}

fn is_block_tag(name: &str) -> bool {
    matches!(
        name,
        "br" | "p"
            | "div"
            | "li"
            | "tr"
            | "table"
            | "ul"
            | "ol"
            | "hr"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

/// Adds a text run to the output. Source whitespace becomes a space, and entities are decoded.
fn push_text(out: &mut String, text: &str) {
    let flat: String = text
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .collect();
    out.push_str(&decode_entities(&flat));
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        match after.find(';').filter(|&semi| semi <= 10) {
            Some(semi) => match decode_entity(&after[..semi]) {
                Some(ch) => {
                    out.push(ch);
                    rest = &after[semi + 1..];
                }
                None => {
                    out.push('&');
                    rest = after;
                }
            },
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn decode_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse::<u32>().ok()?,
            };
            char::from_u32(code)
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Tests: a fake transport that answers synchronously, or holds requests until the test releases them
// ---------------------------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Done = Box<dyn FnOnce(Result<Value, MailError>) + Send>;

    #[derive(Clone)]
    enum Answer {
        Now(Result<Value, MailError>),
        /// Keep the request pending until the test releases it.
        Hold,
    }

    #[derive(Default)]
    struct Fake {
        /// Method, path prefix, answer. The last matching rule wins. Uploads use the method `UPLOAD`.
        rules: Mutex<Vec<(String, String, Answer)>>,
        /// Method, path, body, for every request.
        log: Mutex<Vec<(String, String, Option<Value>)>>,
        /// Requests held by a `Hold` rule.
        held: Mutex<Vec<(String, String, Done)>>,
    }

    impl Fake {
        fn answer(&self, method: &str, prefix: &str, answer: Answer) {
            self.rules
                .lock()
                .unwrap()
                .push((method.to_owned(), prefix.to_owned(), answer));
        }

        fn ok(&self, method: &str, prefix: &str, value: Value) {
            self.answer(method, prefix, Answer::Now(Ok(value)));
        }

        fn fail(&self, method: &str, prefix: &str, status: u16, message: &str) {
            self.answer(
                method,
                prefix,
                Answer::Now(Err(MailError::new(Some(status), None, message))),
            );
        }

        /// A failed send whose body lists one failed recipient with its `E_*` code, in `details`.
        fn fail_failed_recipient(&self, method: &str, prefix: &str, code: &str) {
            let details = serde_json::json!({ "delivered": [], "failed": [{ "address": "x@ext.test", "error": code }] });
            self.answer(
                method,
                prefix,
                Answer::Now(Err(MailError::new(
                    Some(502),
                    Some("send_failed"),
                    "send_failed",
                )
                .with_details(details))),
            );
        }

        fn fail_code(&self, method: &str, prefix: &str, status: u16, code: &str) {
            self.answer(
                method,
                prefix,
                Answer::Now(Err(MailError::new(Some(status), Some(code), code))),
            );
        }

        /// Completes a held request whose path starts with `prefix`.
        fn release(&self, method: &str, prefix: &str, result: Result<Value, MailError>) {
            let done = {
                let mut held = self.held.lock().unwrap();
                let index = held
                    .iter()
                    .position(|(m, p, _)| m == method && p.starts_with(prefix))
                    .expect("a held request matches");
                held.remove(index).2
            };
            done(result);
        }

        /// Bodies of every logged request whose method and path match.
        fn bodies(&self, method: &str, prefix: &str) -> Vec<Value> {
            self.log
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, p, _)| m == method && p.starts_with(prefix))
                .filter_map(|(_, _, body)| body.clone())
                .collect()
        }

        /// Every logged path for a method whose path starts with `prefix`.
        fn paths(&self, method: &str, prefix: &str) -> Vec<String> {
            self.log
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, p, _)| m == method && p.starts_with(prefix))
                .map(|(_, p, _)| p.clone())
                .collect()
        }

        /// Answers a request from the rules, or holds it.
        fn respond(&self, method: &str, path: &str, done: Done) {
            let rule = {
                let rules = self.rules.lock().unwrap();
                rules
                    .iter()
                    .rev()
                    .find(|(m, p, _)| m == method && path.starts_with(p.as_str()))
                    .map(|(_, _, answer)| answer.clone())
            };
            match rule {
                Some(Answer::Now(result)) => done(result),
                Some(Answer::Hold) => {
                    self.held
                        .lock()
                        .unwrap()
                        .push((method.to_owned(), path.to_owned(), done))
                }
                None => done(Err(MailError::new(
                    Some(500),
                    None,
                    format!("no rule for {method} {path}"),
                ))),
            }
        }
    }

    impl MailTransport for Fake {
        fn request(&self, method: &str, path: &str, body: Option<Value>, done: Done) {
            self.log
                .lock()
                .unwrap()
                .push((method.to_owned(), path.to_owned(), body));
            self.respond(method, path, done);
        }

        fn upload(&self, path: &str, filename: &str, mime: &str, bytes: Vec<u8>, done: Done) {
            let body =
                serde_json::json!({ "filename": filename, "mime": mime, "size": bytes.len() });
            self.log
                .lock()
                .unwrap()
                .push(("UPLOAD".to_owned(), path.to_owned(), Some(body)));
            self.respond("UPLOAD", path, done);
        }

        fn download(&self, path: &str, done: Box<dyn FnOnce(Result<Vec<u8>, MailError>) + Send>) {
            self.log
                .lock()
                .unwrap()
                .push(("DOWNLOAD".to_owned(), path.to_owned(), None));
            done(Ok(b"file-bytes".to_vec()));
        }
    }

    /// Notifications the controller sent, shared with the test.
    type Notes = Arc<Mutex<Vec<MailNotification>>>;

    /// A controller whose draft ids come from `ids`, a shared counter. The clock is fixed at 1,000,000 ms.
    fn controller_with(
        fake: &Arc<Fake>,
        can_create: bool,
        ids: Arc<AtomicUsize>,
    ) -> (MailController, Notes) {
        let notes: Notes = Arc::new(Mutex::new(Vec::new()));
        let sink = notes.clone();
        let ctl = MailController::new(
            fake.clone(),
            can_create,
            Arc::new(|| {}),
            Arc::new(move |n| sink.lock().unwrap().push(n)),
            Arc::new(move || format!("draft-{}", ids.fetch_add(1, Ordering::SeqCst) + 1)),
            Arc::new(|| 1_000_000.0),
            Arc::new(|ms: f64| format!("T{}", ms as i64)),
        );
        (ctl, notes)
    }

    fn controller(fake: &Arc<Fake>, can_create: bool) -> (MailController, Notes) {
        controller_with(fake, can_create, Arc::new(AtomicUsize::new(0)))
    }

    fn inboxes_json() -> Value {
        serde_json::json!({ "inboxes": [
            { "id": "a", "address": { "name": "Me", "address": "me@own.test" }, "kind": "named" },
            { "id": "b", "address": { "address": "other@own.test" }, "kind": "named" }
        ]})
    }

    fn thread_list_json(thread_id: &str) -> Value {
        serde_json::json!({ "threads": [{
            "threadId": thread_id,
            "subject": "Hello",
            "participants": [{ "address": "x@ext.test" }],
            "lastDate": 1000,
            "count": 1,
            "unread": 1,
            "snippet": "hi"
        }]})
    }

    fn message_json(id: &str, message_id: &str, references: Value, read: bool) -> Value {
        serde_json::json!({
            "id": id,
            "threadId": "t1",
            "messageId": message_id,
            "references": references,
            "from": { "address": "x@ext.test" },
            "to": [{ "address": "me@own.test" }, { "address": "y@ext.test" }],
            "cc": [{ "address": "z@ext.test" }],
            "subject": "Hello",
            "snippet": "",
            "textBody": "first line",
            "date": 1000,
            "read": read,
            "starred": false,
            "labels": [],
            "attachments": []
        })
    }

    fn draft_json(id: &str, subject: &str, scheduled_at: Option<f64>) -> Value {
        let mut draft = serde_json::json!({
            "id": id,
            "inboxId": "a",
            "from": { "name": "Me", "address": "me@own.test" },
            "to": [{ "address": "x@ext.test" }],
            "cc": [],
            "bcc": [],
            "subject": subject,
            "htmlBody": "<p>hi there</p>",
            "textBody": "hi there",
            "references": ["<m1@ext>"],
            "inReplyTo": "<m1@ext>",
            "attachments": [{
                "id": "att1", "filename": "a.pdf", "mimeType": "application/pdf",
                "size": 2048, "r2Key": "att/a/att1"
            }],
            "updatedAt": 5000
        });
        if let Some(at) = scheduled_at {
            draft["scheduledAt"] = serde_json::json!(at);
        }
        draft
    }

    /// Capabilities, inboxes, settings, and one thread in inbox `a`. Inbox `b` has no threads.
    fn standard(fake: &Fake) {
        fake.ok(
            "GET",
            "/capabilities",
            serde_json::json!({ "sending": true }),
        );
        fake.ok("GET", "/inboxes", inboxes_json());
        fake.ok("GET", "/inboxes/a/threads?", thread_list_json("t1"));
        fake.ok(
            "GET",
            "/inboxes/b/threads?",
            serde_json::json!({ "threads": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/labels",
            serde_json::json!({ "labels": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/b/labels",
            serde_json::json!({ "labels": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/blocklist",
            serde_json::json!({ "patterns": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/b/blocklist",
            serde_json::json!({ "patterns": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "html": "", "text": "" } }),
        );
        fake.ok(
            "GET",
            "/inboxes/b/signature",
            serde_json::json!({ "signature": { "html": "", "text": "" } }),
        );
        fake.ok(
            "PUT",
            "/inboxes/a/drafts/",
            serde_json::json!({ "draft": {} }),
        );
    }

    fn compose(to: &str, subject: &str, body: &str) -> MailComposeData {
        MailComposeData {
            from_index: 0,
            to: to.to_owned(),
            subject: subject.to_owned(),
            body: body.to_owned(),
            ..Default::default()
        }
    }

    fn one_thread(fake: &Fake, messages: Value) {
        fake.ok(
            "GET",
            "/inboxes/a/threads/t1",
            serde_json::json!({ "messages": messages }),
        );
    }

    #[test]
    fn initial_load_reads_inboxes_threads_and_capabilities() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        let view = ctl.view();
        assert_eq!(view.state, "ready");
        assert!(view.can_send);
        assert!(view.can_create);
        assert_eq!(view.inboxes.len(), 2);
        assert!(view.inboxes[0].selected);
        assert_eq!(view.inboxes[0].name, "Me");
        assert_eq!(view.inboxes[1].name, "other@own.test");
        assert_eq!(view.folders.len(), 7);
        assert!(view.folders[0].selected);
        assert_eq!(view.threads.len(), 1);
        assert!(view.threads[0].unread);
        assert!(!view.has_more);
        assert_eq!(
            view.senders
                .iter()
                .map(|s| s.address.as_str())
                .collect::<Vec<_>>(),
            vec!["me@own.test", "other@own.test"]
        );
    }

    #[test]
    fn not_found_and_not_implemented_mean_unavailable() {
        for status in [404, 501] {
            let fake = Arc::new(Fake::default());
            fake.fail("GET", "/capabilities", 404, "not found");
            fake.fail("GET", "/inboxes", status, "not found");
            let (ctl, _) = controller(&fake, false);
            ctl.opened();
            let view = ctl.view();
            assert_eq!(view.state, "unavailable");
            assert_eq!(view.error, "Mail isn't set up on this server yet.");
        }
    }

    #[test]
    fn other_failures_mean_error() {
        let fake = Arc::new(Fake::default());
        fake.fail("GET", "/capabilities", 500, "boom");
        fake.fail("GET", "/inboxes", 500, "boom");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        let view = ctl.view();
        assert_eq!(view.state, "error");
        assert_eq!(view.error, "boom");
    }

    #[test]
    fn compose_new_opens_before_the_first_load_finishes() {
        let fake = Arc::new(Fake::default());
        let (ctl, _) = controller(&fake, false);
        ctl.compose_new();
        assert!(ctl.view().compose_open);
    }

    #[test]
    fn stale_thread_replies_are_ignored() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer("GET", "/inboxes/a/threads?", Answer::Hold);
        fake.ok("GET", "/inboxes/b/threads?", thread_list_json("tb"));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.inbox_picked("b");
        assert_eq!(ctl.view().threads[0].id, "tb");
        fake.release("GET", "/inboxes/a/threads?", Ok(thread_list_json("ta")));
        let view = ctl.view();
        assert_eq!(view.threads.len(), 1);
        assert_eq!(view.threads[0].id, "tb");
    }

    #[test]
    fn failed_send_keeps_the_dialog_and_text() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.fail("POST", "/inboxes/a/send", 500, "boom");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello there"));
        let view = ctl.view();
        assert!(view.compose_open);
        assert_eq!(view.compose.to, "x@ext.test");
        assert_eq!(view.compose.subject, "Hi");
        assert_eq!(view.compose.body, "Hello there");
        assert!(!view.compose.sending);
        assert_eq!(view.compose.error, "boom");
    }

    #[test]
    fn payment_required_explains_workers_paid() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.fail_code("POST", "/inboxes/a/send", 402, "sending_unavailable");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello"));
        let view = ctl.view();
        assert!(view.compose_open);
        assert!(view.compose.error.contains("Workers Paid"));
    }

    #[test]
    fn send_validates_recipients() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("", "Hi", "Hello"));
        assert_eq!(ctl.view().compose.error, "Add at least one recipient.");
        ctl.compose_send(compose("not-an-address", "Hi", "Hello"));
        assert!(
            ctl.view()
                .compose
                .error
                .contains("isn't a valid email address")
        );
        assert!(fake.bodies("POST", "/inboxes/a/send").is_empty());
    }

    #[test]
    fn reply_all_leaves_out_own_addresses_and_the_target() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        one_thread(
            &fake,
            serde_json::json!([message_json("m1", "<m1@ext>", serde_json::json!([]), true)]),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.reply(true);
        let view = ctl.view();
        assert!(view.compose_open);
        assert_eq!(view.compose.to, "x@ext.test");
        assert_eq!(view.compose.cc, "y@ext.test, z@ext.test");
        assert_eq!(view.compose.subject, "Re: Hello");
    }

    #[test]
    fn a_reply_carries_in_reply_to_and_references() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        one_thread(
            &fake,
            serde_json::json!([
                message_json("m1", "<m1@ext>", serde_json::json!([]), true),
                message_json("m2", "<m2@ext>", serde_json::json!(["<m1@ext>"]), true)
            ]),
        );
        fake.ok(
            "POST",
            "/inboxes/a/send",
            serde_json::json!({ "messageId": "<s1>", "id": "s1" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.reply(false);
        ctl.compose_send(compose("x@ext.test", "Re: Hello", "Thanks"));
        // The draft is saved with the threading headers, then sent by its id.
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0]["inReplyTo"], "<m2@ext>");
        assert_eq!(
            saved[0]["references"],
            serde_json::json!(["<m1@ext>", "<m2@ext>"])
        );
        assert_eq!(saved[0]["textBody"], "Thanks");
        assert_eq!(saved[0]["htmlBody"], "<p>Thanks</p>");
        let sent = fake.bodies("POST", "/inboxes/a/send");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["draftId"], "draft-1");
        let view = ctl.view();
        assert!(!view.compose_open);
        assert_eq!(view.notice, "Message sent.");
    }

    #[test]
    fn opening_a_thread_marks_unread_messages_read() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        one_thread(
            &fake,
            serde_json::json!([message_json("m1", "<m1@ext>", serde_json::json!([]), false)]),
        );
        fake.ok(
            "PATCH",
            "/inboxes/a/messages",
            serde_json::json!({ "ok": true }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        let patches = fake.bodies("PATCH", "/inboxes/a/messages");
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0]["ids"], serde_json::json!(["m1"]));
        assert_eq!(patches[0]["patch"]["read"], true);
        assert_eq!(ctl.view().messages[0].body, "first line");
    }

    #[test]
    fn starring_one_message_leaves_the_others_alone() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        one_thread(
            &fake,
            serde_json::json!([
                message_json("m1", "<m1@ext>", serde_json::json!([]), true),
                message_json("m2", "<m2@ext>", serde_json::json!([]), true)
            ]),
        );
        fake.ok(
            "PATCH",
            "/inboxes/a/messages",
            serde_json::json!({ "ok": true }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.star_toggled("m1", true);
        let patches = fake.bodies("PATCH", "/inboxes/a/messages");
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0]["ids"], serde_json::json!(["m1"]));
        assert_eq!(patches[0]["patch"]["starred"], true);
        let view = ctl.view();
        assert!(view.messages[0].starred);
        assert!(!view.messages[1].starred);
    }

    #[test]
    fn repeated_saves_reuse_the_draft_id() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "PUT",
            "/inboxes/a/drafts/",
            serde_json::json!({ "draft": {} }),
        );
        let ids = Arc::new(AtomicUsize::new(0));
        let (ctl, _) = controller_with(&fake, false, ids.clone());
        ctl.opened();
        ctl.compose_new();
        ctl.compose_save(compose("x@ext.test", "Hi", "one"));
        ctl.compose_save(compose("x@ext.test", "Hi", "two"));
        let paths = fake.paths("PUT", "/inboxes/a/drafts/");
        assert_eq!(paths.len(), 2);
        assert_eq!(paths[0], paths[1]);
        assert_eq!(ids.load(Ordering::SeqCst), 1);
        assert!(ctl.view().compose_open);
    }

    #[test]
    fn draft_ids_are_unique_across_controllers() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "PUT",
            "/inboxes/a/drafts/",
            serde_json::json!({ "draft": {} }),
        );
        // The two controllers share one id source, as two apps with one UUID generator would.
        let shared = Arc::new(AtomicUsize::new(0));
        let (first, _) = controller_with(&fake, false, shared.clone());
        let (second, _) = controller_with(&fake, false, shared.clone());
        for ctl in [&first, &second] {
            ctl.opened();
            ctl.compose_new();
            ctl.compose_save(compose("x@ext.test", "Hi", "body"));
        }
        let paths = fake.paths("PUT", "/inboxes/a/drafts/");
        assert_eq!(paths.len(), 2);
        assert_ne!(paths[0], paths[1]);
    }

    #[test]
    fn opening_and_sending_a_saved_draft_keeps_its_attachments() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft_json("d1", "Saved", None)] }),
        );
        fake.ok(
            "POST",
            "/inboxes/a/send",
            serde_json::json!({ "messageId": "<s>", "id": "s" }),
        );
        fake.ok(
            "DELETE",
            "/inboxes/a/drafts/d1",
            serde_json::json!({ "ok": true }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("drafts");
        ctl.thread_picked("d1");
        let view = ctl.view();
        assert!(view.compose_open);
        assert_eq!(view.compose.subject, "Saved");
        assert_eq!(view.compose.to, "x@ext.test");
        assert_eq!(view.compose_attachments[0].name, "a.pdf");
        assert_eq!(view.compose_attachments[0].size, "2 KB");
        ctl.compose_send(view.compose.clone());
        // The saved draft keeps its attachments, and the send names the draft so the server deletes it.
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/d1");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0]["attachments"][0]["r2Key"], "att/a/att1");
        assert_eq!(saved[0]["inReplyTo"], "<m1@ext>");
        assert!(saved[0].get("scheduledAt").is_none());
        let sent = fake.bodies("POST", "/inboxes/a/send");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["draftId"], "d1");
        assert!(fake.paths("DELETE", "/inboxes/a/drafts/d1").is_empty());
    }

    #[test]
    fn scheduled_drafts_are_not_listed_under_drafts() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [
                draft_json("plain", "Plain", None),
                draft_json("later", "Later", Some(9000.0))
            ]}),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("drafts");
        let drafts = ctl.view().threads;
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].id, "plain");
        assert_eq!(drafts[0].sender, "x@ext.test");
        ctl.folder_picked("scheduled");
        let scheduled = ctl.view().threads;
        assert_eq!(scheduled.len(), 1);
        assert_eq!(scheduled[0].id, "later");
    }

    #[test]
    fn refresh_keeps_an_open_compose_and_thread() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        one_thread(
            &fake,
            serde_json::json!([message_json("m1", "<m1@ext>", serde_json::json!([]), true)]),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.compose_new();
        ctl.refresh();
        let view = ctl.view();
        assert!(view.compose_open);
        assert_eq!(view.thread_id, "t1");
        assert_eq!(fake.paths("GET", "/inboxes/a/threads?").len(), 2);
    }

    #[test]
    fn load_more_pages_with_before() {
        let fake = Arc::new(Fake::default());
        fake.ok(
            "GET",
            "/capabilities",
            serde_json::json!({ "sending": true }),
        );
        fake.ok("GET", "/inboxes", inboxes_json());
        fake.ok(
            "GET",
            "/inboxes/a/labels",
            serde_json::json!({ "labels": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/blocklist",
            serde_json::json!({ "patterns": [] }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "text": "" } }),
        );
        fake.ok(
            "GET",
            "/inboxes/b/signature",
            serde_json::json!({ "signature": { "text": "" } }),
        );
        let full_page: Vec<Value> = (0..THREAD_PAGE)
            .map(|i| {
                serde_json::json!({
                    "threadId": format!("t{i}"), "subject": "s", "participants": [],
                    "lastDate": 1000 - i as i64, "count": 1, "unread": 0, "snippet": ""
                })
            })
            .collect();
        fake.ok(
            "GET",
            "/inboxes/a/threads?",
            serde_json::json!({ "threads": full_page }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/threads?folder=inbox&limit=50&before=951",
            serde_json::json!({ "threads": [{
                "threadId": "older", "subject": "s", "participants": [],
                "lastDate": 900, "count": 1, "unread": 0, "snippet": ""
            }]}),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        let view = ctl.view();
        assert_eq!(view.threads.len(), THREAD_PAGE);
        assert!(view.has_more);
        ctl.load_more();
        let view = ctl.view();
        assert_eq!(view.threads.len(), THREAD_PAGE + 1);
        assert!(!view.has_more);
    }

    #[test]
    fn create_inbox_conflict_keeps_the_form_open() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.fail_code("POST", "/registry", 409, "address_exists");
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.create_new();
        ctl.create_submit("dup@own.test", "");
        let view = ctl.view();
        assert!(view.create_open);
        assert!(!view.creating);
        assert_eq!(
            view.create_error,
            "An inbox already exists for that address."
        );
    }

    #[test]
    fn create_inbox_rejects_a_bad_address_without_a_request() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.create_new();
        ctl.create_submit("nope", "");
        assert_eq!(ctl.view().create_error, "Enter a valid email address.");
        assert!(fake.bodies("POST", "/registry").is_empty());
    }

    #[test]
    fn html_to_text_drops_scripts_and_decodes_entities() {
        let text = html_to_text(
            "<html><head><style>p{color:red}</style></head><body><script>alert(1)</script>\
             <p>Tom &amp; Jerry &#39;s &lt;3</p><p>Line&nbsp;two</p></body></html>",
        );
        assert_eq!(text, "Tom & Jerry 's <3\n\nLine two");
    }

    #[test]
    fn dates_and_sizes_format() {
        assert_eq!(format_date(0.0), "1970-01-01 00:00");
        assert_eq!(format_date(1_700_000_000_000.0), "2023-11-14 22:13");
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(12 * 1024), "12 KB");
        assert_eq!(format_size(3 * 1024 * 1024 / 2), "1.5 MB");
    }

    #[test]
    fn recipients_accept_names_and_separators() {
        let list = parse_recipients("Ann <ann@x.test>; \"Bob\" <bob@x.test>, cy@x.test");
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].name.as_deref(), Some("Ann"));
        assert_eq!(list[1].name.as_deref(), Some("Bob"));
        assert_eq!(list[2].address, "cy@x.test");
        assert!(is_plausible_address("a.b@sub.example.org"));
        assert!(!is_plausible_address("a@b"));
        assert!(!is_plausible_address("a b@c.test"));
    }

    // --- A. Attachments ------------------------------------------------------------------------------------------

    #[test]
    fn attach_file_uploads_and_removes() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "UPLOAD",
            "/inboxes/a/attachments",
            serde_json::json!({ "id": "up1", "filename": "n.txt", "mimeType": "text/plain", "size": 3, "r2Key": "att/a/up1" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.attach_file("n.txt", "text/plain", b"abc".to_vec());
        let view = ctl.view();
        assert!(!view.compose_uploading);
        assert_eq!(view.compose_attachments.len(), 1);
        assert_eq!(view.compose_attachments[0].name, "n.txt");
        ctl.compose_attachment_removed("up1");
        assert!(ctl.view().compose_attachments.is_empty());
    }

    #[test]
    fn oversize_files_are_refused_without_an_upload() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let too_big = vec![0u8; (MAX_ATTACHMENT_BYTES + 1) as usize];
        ctl.attach_file("big.bin", "application/octet-stream", too_big);
        assert!(fake.paths("UPLOAD", "/inboxes/a/attachments").is_empty());
        assert_eq!(ctl.view().compose.error, "That file is over 18 MB.");
    }

    #[test]
    fn sending_waits_for_an_upload() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer("UPLOAD", "/inboxes/a/attachments", Answer::Hold);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.attach_file("n.txt", "text/plain", b"abc".to_vec());
        assert!(ctl.view().compose_uploading);
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello"));
        assert!(fake.bodies("POST", "/inboxes/a/send").is_empty());
        assert_eq!(ctl.view().compose.error, "Wait for the uploads to finish.");
    }

    #[test]
    fn an_upload_finishing_after_compose_closed_is_ignored() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer("UPLOAD", "/inboxes/a/attachments", Answer::Hold);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.attach_file("n.txt", "text/plain", b"abc".to_vec());
        ctl.compose_closed();
        fake.release(
            "UPLOAD",
            "/inboxes/a/attachments",
            Ok(serde_json::json!({ "id": "up1", "filename": "n.txt", "mimeType": "text/plain", "size": 3, "r2Key": "att/a/up1" })),
        );
        let view = ctl.view();
        assert!(!view.compose_open);
        assert!(view.compose_attachments.is_empty());
        assert!(!view.compose_uploading);
    }

    #[test]
    fn forward_reuses_the_original_attachment_keys() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["attachments"] = serde_json::json!([{
            "id": "att9", "filename": "f.pdf", "mimeType": "application/pdf", "size": 10, "r2Key": "att/a/att9"
        }]);
        one_thread(&fake, serde_json::json!([message]));
        fake.ok(
            "POST",
            "/inboxes/a/send",
            serde_json::json!({ "messageId": "<s>", "id": "s" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.forward();
        ctl.compose_send(compose("x@ext.test", "Fwd: Hello", "see attached"));
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/");
        assert_eq!(saved[0]["attachments"][0]["r2Key"], "att/a/att9");
    }

    #[test]
    fn attachment_opened_returns_the_name_and_bytes() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["attachments"] = serde_json::json!([{
            "id": "att9", "filename": "f.pdf", "mimeType": "application/pdf", "size": 10, "r2Key": "att/a/att9"
        }]);
        one_thread(&fake, serde_json::json!([message]));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        let got = Arc::new(Mutex::new(None::<(String, Vec<u8>)>));
        let sink = got.clone();
        ctl.attachment_opened(
            "m1",
            "att9",
            Box::new(move |result| {
                *sink.lock().unwrap() = result.ok();
            }),
        );
        let (name, bytes) = got.lock().unwrap().clone().expect("download finished");
        assert_eq!(name, "f.pdf");
        assert_eq!(bytes, b"file-bytes".to_vec());
    }

    // --- B. Live updates ----------------------------------------------------------------------------------------

    #[test]
    fn bad_event_json_is_ignored() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, notes) = controller(&fake, false);
        ctl.opened();
        ctl.on_event("not json");
        ctl.on_event(r#"{"type":"unknown"}"#);
        assert!(notes.lock().unwrap().is_empty());
    }

    #[test]
    fn a_duplicate_message_event_notifies_once() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, notes) = controller(&fake, false);
        ctl.opened();
        let event = r#"{"type":"message","inboxId":"a","threadId":"t9","messageId":"<n1>","subject":"Yo","from":{"name":"Ann","address":"ann@ext.test"}}"#;
        ctl.on_event(event);
        ctl.on_event(event);
        let notes = notes.lock().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].sender, "Ann");
        assert_eq!(notes[0].subject, "Yo");
        assert_eq!(notes[0].thread_id, "t9");
    }

    #[test]
    fn a_changed_event_reloads_only_the_selected_inbox() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        let before = fake.paths("GET", "/inboxes/a/threads?").len();
        ctl.on_event(r#"{"type":"changed","inboxId":"b"}"#);
        assert_eq!(fake.paths("GET", "/inboxes/a/threads?").len(), before);
        ctl.on_event(r#"{"type":"changed","inboxId":"a"}"#);
        assert_eq!(fake.paths("GET", "/inboxes/a/threads?").len(), before + 1);
    }

    #[test]
    fn open_thread_switches_inbox_and_opens_the_thread() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/b/threads/t5",
            serde_json::json!({ "messages": [] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.open_thread("b", "t5");
        let view = ctl.view();
        assert!(view.inboxes[1].selected);
        assert_eq!(view.thread_id, "t5");
        assert_eq!(fake.paths("GET", "/inboxes/b/threads/t5").len(), 1);
    }

    // --- C. Settings -------------------------------------------------------------------------------------------

    #[test]
    fn a_new_compose_inserts_the_signature_once() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "text": "Ann" } }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        assert_eq!(ctl.view().compose.body, "\n\n-- \nAnn");
    }

    #[test]
    fn changing_from_swaps_an_unedited_signature_only() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "text": "Ann" } }),
        );
        fake.ok(
            "GET",
            "/inboxes/b/signature",
            serde_json::json!({ "signature": { "text": "Bee" } }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let mut data = ctl.view().compose;
        data.from_index = 1;
        ctl.compose_save(data.clone());
        assert_eq!(ctl.view().compose.body, "\n\n-- \nBee");

        // The user edits the signature, so a From change leaves it alone.
        let mut edited = ctl.view().compose;
        edited.body = "Edited by hand".to_owned();
        edited.from_index = 0;
        ctl.compose_save(edited);
        assert_eq!(ctl.view().compose.body, "Edited by hand");
    }

    #[test]
    fn a_reopened_draft_gets_no_signature() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "text": "Ann" } }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft_json("d1", "S", None)] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("drafts");
        ctl.thread_picked("d1");
        assert_eq!(ctl.view().compose.body, "hi there");
    }

    #[test]
    fn label_picked_filters_without_the_folder() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/threads?label=urgent",
            serde_json::json!({ "threads": [] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.label_picked("urgent");
        assert_eq!(
            fake.paths("GET", "/inboxes/a/threads?label=urgent").len(),
            1
        );
        assert!(ctl.view().labels.is_empty());
        ctl.label_picked("");
        assert_eq!(
            fake.paths("GET", "/inboxes/a/threads?folder=inbox").len(),
            2
        );
    }

    #[test]
    fn block_add_posts_the_pattern_and_reloads() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "POST",
            "/inboxes/a/blocklist",
            serde_json::json!({ "ok": true }),
        );
        fake.ok(
            "GET",
            "/inboxes/a/blocklist",
            serde_json::json!({ "patterns": ["spam@bad.test"] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.block_add("spam@bad.test");
        assert_eq!(
            fake.bodies("POST", "/inboxes/a/blocklist")[0]["pattern"],
            "spam@bad.test"
        );
        assert_eq!(ctl.view().blocks, vec!["spam@bad.test".to_owned()]);
    }

    #[test]
    fn signature_save_stores_text_and_escaped_html() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "PUT",
            "/inboxes/a/signature",
            serde_json::json!({ "ok": true }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.signature_save("<b>Ann</b>");
        let body = &fake.bodies("PUT", "/inboxes/a/signature")[0];
        assert_eq!(body["text"], "<b>Ann</b>");
        assert_eq!(body["html"], "&lt;b&gt;Ann&lt;/b&gt;");
        assert_eq!(ctl.view().signature_text, "<b>Ann</b>");
    }

    // --- D. Scheduling -----------------------------------------------------------------------------------------

    #[test]
    fn a_past_schedule_time_is_refused() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_schedule(compose("x@ext.test", "Hi", "Later"), 500_000.0);
        assert_eq!(ctl.view().compose.error, "Pick a time in the future.");
        assert!(fake.paths("PUT", "/inboxes/a/drafts/").is_empty());
    }

    #[test]
    fn scheduling_needs_sending_and_refuses_without_it() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer(
            "GET",
            "/capabilities",
            Answer::Now(Ok(serde_json::json!({ "sending": false }))),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_schedule(compose("x@ext.test", "Hi", "Later"), 2_000_000.0);
        assert!(ctl.view().compose.error.contains("sending"));
        assert!(fake.paths("PUT", "/inboxes/a/drafts/").is_empty());
    }

    #[test]
    fn a_future_schedule_saves_with_scheduled_at() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "PUT",
            "/inboxes/a/drafts/",
            serde_json::json!({ "draft": {} }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_schedule(compose("x@ext.test", "Hi", "Later"), 2_000_000.0);
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/");
        assert_eq!(saved[0]["scheduledAt"], 2_000_000.0);
        assert_eq!(ctl.view().notice, "Scheduled.");
        // A successful schedule closes the dialog, so it cannot be sent a second time from it.
        assert!(!ctl.view().compose_open);
    }

    #[test]
    fn a_failed_schedule_keeps_the_dialog_open() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.fail("PUT", "/inboxes/a/drafts/", 500, "boom");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_schedule(compose("x@ext.test", "Hi", "Later"), 2_000_000.0);
        let view = ctl.view();
        assert!(view.compose_open);
        assert_eq!(view.compose.body, "Later");
        assert_eq!(view.compose.error, "boom");
    }

    #[test]
    fn sending_clears_an_existing_schedule_before_sending_by_id() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft_json("later", "L", Some(9000.0))] }),
        );
        fake.ok(
            "POST",
            "/inboxes/a/send",
            serde_json::json!({ "messageId": "<s>", "id": "s" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("scheduled");
        ctl.thread_picked("later");
        let view = ctl.view();
        ctl.compose_send(view.compose.clone());
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/later");
        assert_eq!(saved.len(), 1);
        assert!(saved[0].get("scheduledAt").is_none());
        assert_eq!(
            fake.bodies("POST", "/inboxes/a/send")[0]["draftId"],
            "later"
        );
    }

    #[test]
    fn a_partial_send_keeps_the_dialog_with_a_retry_message() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer(
            "POST",
            "/inboxes/a/send",
            Answer::Now(Err(MailError::new(
                Some(502),
                Some("send_failed"),
                "send_failed",
            ))),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello"));
        let view = ctl.view();
        assert!(view.compose_open);
        assert!(!view.compose.sending);
        assert!(view.compose.error.contains("will be retried"));
    }

    #[test]
    fn a_send_warning_becomes_the_notice() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "POST",
            "/inboxes/a/send",
            serde_json::json!({ "messageId": "<s>", "id": "s", "warning": "saved_to_sent_failed" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello"));
        assert!(!ctl.view().compose_open);
        assert!(ctl.view().notice.contains("couldn't be saved"));
    }

    #[test]
    fn a_second_send_while_one_is_in_flight_is_ignored() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer("PUT", "/inboxes/a/drafts/", Answer::Hold);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello"));
        ctl.compose_send(compose("x@ext.test", "Hi", "Hello"));
        ctl.compose_save(compose("x@ext.test", "Hi", "Hello"));
        assert_eq!(fake.paths("PUT", "/inboxes/a/drafts/").len(), 1);
    }

    #[test]
    fn a_draft_with_a_send_error_shows_it_when_opened() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let mut draft = draft_json("d2", "Stuck", None);
        draft["sendError"] = serde_json::json!("delivery_failed: x@ext.test");
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("drafts");
        ctl.thread_picked("d2");
        assert!(ctl.view().compose.error.contains("delivery_failed"));
    }

    #[test]
    fn cancelling_a_schedule_clears_scheduled_at() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft_json("later", "L", Some(9000.0))] }),
        );
        fake.ok(
            "PUT",
            "/inboxes/a/drafts/later",
            serde_json::json!({ "draft": {} }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("scheduled");
        ctl.schedule_cancelled("later");
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/later");
        assert_eq!(saved.len(), 1);
        assert!(saved[0].get("scheduledAt").is_none());
    }

    #[test]
    fn compose_from_changed_swaps_the_signature_and_keeps_the_fields() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "text": "Ann" } }),
        );
        fake.ok(
            "GET",
            "/inboxes/b/signature",
            serde_json::json!({ "signature": { "text": "Bee" } }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let mut data = ctl.view().compose;
        data.to = "x@ext.test".to_owned();
        data.subject = "Keep me".to_owned();
        ctl.compose_from_changed(1, data);
        let view = ctl.view();
        assert_eq!(view.compose.from_index, 1);
        assert_eq!(view.compose.body, "\n\n-- \nBee");
        assert_eq!(view.compose.to, "x@ext.test");
        assert_eq!(view.compose.subject, "Keep me");
        assert!(view.compose_open);
    }

    #[test]
    fn compose_from_changed_keeps_an_edited_body() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/signature",
            serde_json::json!({ "signature": { "text": "Ann" } }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let mut data = ctl.view().compose;
        data.body = "My own words".to_owned();
        ctl.compose_from_changed(1, data);
        let view = ctl.view();
        assert_eq!(view.compose.from_index, 1);
        assert_eq!(view.compose.body, "My own words");
    }

    #[test]
    fn compose_from_changed_ignores_an_out_of_range_index() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let data = ctl.view().compose;
        ctl.compose_from_changed(9, data);
        assert_eq!(ctl.view().compose.from_index, 0);
    }

    #[test]
    fn format_bold_and_italic_with_and_without_a_selection() {
        assert_eq!(
            format_selection("hello", "bold", 0, 5),
            ("**hello**".to_owned(), 2, 7)
        );
        assert_eq!(
            format_selection("hello", "bold", 0, 0),
            ("****hello".to_owned(), 2, 2)
        );
        assert_eq!(
            format_selection("hello", "italic", 1, 4),
            ("h*ell*o".to_owned(), 2, 5)
        );
        assert_eq!(
            format_selection("hello", "italic", 5, 5),
            ("hello**".to_owned(), 6, 6)
        );
    }

    #[test]
    fn format_reversed_selection_wraps_the_same_text() {
        assert_eq!(
            format_selection("hello", "bold", 5, 0),
            format_selection("hello", "bold", 0, 5)
        );
    }

    #[test]
    fn format_link_selects_the_url_placeholder() {
        let (text, anchor, cursor) = format_selection("see docs", "link", 4, 8);
        assert_eq!(text, "see [docs](https://)");
        assert_eq!(&text[anchor..cursor], "https://");
        let (text, anchor, cursor) = format_selection("", "link", 0, 0);
        assert_eq!(text, "[link text](https://)");
        assert_eq!(&text[anchor..cursor], "https://");
    }

    #[test]
    fn format_handles_emoji_and_accents_without_panicking() {
        // "é" is 2 bytes and "😀" is 4 bytes.
        let body = "café 😀 ok";
        let (text, anchor, cursor) = format_selection(body, "bold", 0, body.len());
        assert_eq!(text, "**café 😀 ok**");
        assert_eq!((anchor, cursor), (2, body.len() + 2));
        // Byte 4 is inside "é" (moves to 3) and byte 9 is inside the emoji (moves to 6).
        let (text, _, _) = format_selection(body, "bold", 4, 9);
        assert_eq!(text, "caf**é **😀 ok");
    }

    #[test]
    fn format_moves_offsets_inside_a_character_down_to_its_start() {
        // Byte 4 is in the middle of "é" (bytes 3..5), so it moves to 3.
        let (text, anchor, cursor) = format_selection("café", "bold", 4, 4);
        assert_eq!(text, "caf****é");
        assert_eq!((anchor, cursor), (5, 5));
        // With the end at 5, the selection is "é" (3..5) and is wrapped.
        let (text, anchor, cursor) = format_selection("café", "bold", 4, 5);
        assert_eq!(text, "caf**é**");
        assert_eq!((anchor, cursor), (5, 7));
    }

    #[test]
    fn format_clamps_offsets_past_the_end() {
        let (text, anchor, cursor) = format_selection("ab", "italic", 0, 99);
        assert_eq!(text, "*ab*");
        assert_eq!((anchor, cursor), (1, 3));
        let (text, anchor, cursor) = format_selection("ab", "italic", 99, 99);
        assert_eq!(text, "ab**");
        assert_eq!((anchor, cursor), (3, 3));
    }

    #[test]
    fn format_empty_body_inserts_at_zero() {
        assert_eq!(
            format_selection("", "bold", 0, 0),
            ("****".to_owned(), 2, 2)
        );
        assert_eq!(format_selection("", "list", 0, 0), ("- ".to_owned(), 0, 2));
    }

    #[test]
    fn format_unknown_kind_returns_the_body_with_clamped_offsets() {
        assert_eq!(
            format_selection("ab", "strike", 9, 1),
            ("ab".to_owned(), 2, 1)
        );
    }

    #[test]
    fn format_list_prefixes_each_touched_line() {
        // Selecting from the middle of "one" to the middle of "three" touches all three lines.
        let body = "one\ntwo\nthree";
        let (text, anchor, cursor) = format_selection(body, "list", 1, 11);
        assert_eq!(text, "- one\n- two\n- three");
        assert_eq!(anchor, 0);
        assert_eq!(cursor, text.len());
    }

    #[test]
    fn format_list_leaves_out_a_line_that_starts_at_the_end_of_the_selection() {
        // hi (4) is the start of "two", so only "one" changes.
        let body = "one\ntwo";
        let (text, anchor, cursor) = format_selection(body, "list", 0, 4);
        assert_eq!(text, "- one\ntwo");
        assert_eq!((anchor, cursor), (0, 5));
    }

    #[test]
    fn format_list_without_a_selection_changes_only_the_cursor_line() {
        let body = "one\ntwo\nthree";
        let (text, anchor, cursor) = format_selection(body, "list", 5, 5);
        assert_eq!(text, "one\n- two\nthree");
        assert_eq!((anchor, cursor), (4, 9));
    }

    #[test]
    fn format_list_reversed_selection_matches_forward() {
        let body = "one\ntwo\nthree";
        assert_eq!(
            format_selection(body, "list", 11, 1),
            format_selection(body, "list", 1, 11)
        );
    }

    /// `GET /inboxes` with send-as aliases on inbox `a`, no aliases on `b`, and Personal's catch-all `c`.
    fn use_aliases(fake: &Fake) {
        fake.ok(
            "GET",
            "/inboxes",
            serde_json::json!({ "inboxes": [
                { "id": "a", "address": { "name": "Me", "address": "me@own.test" }, "kind": "named",
                  "sendAs": [{ "name": "Me", "address": "me@own.test" }, { "address": "alias@own.test" }] },
                { "id": "b", "address": { "address": "other@own.test" }, "kind": "named", "sendAs": [] },
                { "id": "c", "address": { "address": "*" }, "kind": "catchall", "sendAs": [] }
            ]}),
        );
    }

    #[test]
    fn senders_flatten_aliases_and_never_offer_the_catchall() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        use_aliases(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        let view = ctl.view();
        let addresses: Vec<&str> = view.senders.iter().map(|s| s.address.as_str()).collect();
        assert_eq!(
            addresses,
            vec!["me@own.test", "alias@own.test", "other@own.test"]
        );
        let inboxes: Vec<&str> = view.senders.iter().map(|s| s.inbox_id.as_str()).collect();
        assert_eq!(inboxes, vec!["a", "a", "b"]);
        assert!(!addresses.contains(&"*"));
    }

    #[test]
    fn an_alias_sends_from_its_own_inbox() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        use_aliases(&fake);
        fake.ok(
            "POST",
            "/inboxes/a/send",
            serde_json::json!({ "messageId": "<s>", "id": "s" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let mut data = ctl.view().compose;
        data.from_index = 1;
        data.to = "x@ext.test".to_owned();
        data.subject = "Hi".to_owned();
        data.body = "Hello".to_owned();
        ctl.compose_send(data);
        let saved = fake.bodies("PUT", "/inboxes/a/drafts/");
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0]["from"]["address"], "alias@own.test");
        assert_eq!(fake.paths("POST", "/inboxes/a/send").len(), 1);
    }

    #[test]
    fn a_reply_defaults_to_the_address_it_was_sent_to() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        use_aliases(&fake);
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["to"] = serde_json::json!([{ "address": "alias@own.test" }]);
        one_thread(&fake, serde_json::json!([message]));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.reply(false);
        assert_eq!(ctl.view().compose.from_index, 1);
    }

    #[test]
    fn a_draft_with_attachments_cannot_move_to_another_inbox() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft_json("d1", "Files", None)] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.folder_picked("drafts");
        ctl.thread_picked("d1");
        let mut data = ctl.view().compose;
        data.from_index = 1;
        ctl.compose_from_changed(1, data.clone());
        ctl.compose_save(data);
        assert!(ctl.view().compose.error.contains("Attachments can't move"));
        assert!(fake.paths("PUT", "/inboxes/b/drafts/").is_empty());
    }

    /// Opens draft `d1` (with no attachments) from inbox `a`, then saves it from inbox `b`.
    fn move_plain_draft(fake: &Arc<Fake>, removal_works: bool) -> MailController {
        let mut draft = draft_json("d1", "Plain", None);
        draft["attachments"] = serde_json::json!([]);
        fake.ok(
            "GET",
            "/inboxes/a/drafts",
            serde_json::json!({ "drafts": [draft] }),
        );
        fake.ok(
            "PUT",
            "/inboxes/b/drafts/",
            serde_json::json!({ "draft": {} }),
        );
        if removal_works {
            fake.ok(
                "DELETE",
                "/inboxes/a/drafts/d1",
                serde_json::json!({ "ok": true }),
            );
        } else {
            fake.fail("DELETE", "/inboxes/a/drafts/d1", 500, "stuck");
        }
        let (ctl, _) = controller(fake, false);
        ctl.opened();
        ctl.folder_picked("drafts");
        ctl.thread_picked("d1");
        let mut data = ctl.view().compose;
        data.from_index = 1;
        ctl.compose_from_changed(1, data.clone());
        ctl.compose_save(data);
        ctl
    }

    fn log_position(fake: &Fake, method: &str, path: &str) -> Option<usize> {
        fake.log
            .lock()
            .unwrap()
            .iter()
            .position(|(m, p, _)| m == method && p.starts_with(path))
    }

    #[test]
    fn a_moved_draft_is_cleared_saved_in_the_new_inbox_then_removed_from_the_old() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let ctl = move_plain_draft(&fake, true);
        let cleared_old =
            log_position(&fake, "PUT", "/inboxes/a/drafts/d1").expect("old copy cleared");
        let saved_new = log_position(&fake, "PUT", "/inboxes/b/drafts/d1").expect("new copy saved");
        let removed_old =
            log_position(&fake, "DELETE", "/inboxes/a/drafts/d1").expect("old copy removed");
        assert!(cleared_old < saved_new && saved_new < removed_old);
        let old_body = &fake.bodies("PUT", "/inboxes/a/drafts/d1")[0];
        assert!(old_body.get("scheduledAt").is_none());
        assert_eq!(
            fake.bodies("PUT", "/inboxes/b/drafts/d1")[0]["from"]["address"],
            "other@own.test"
        );
        assert!(ctl.view().compose.error.is_empty());
    }

    #[test]
    fn a_failed_removal_of_the_old_copy_blocks_the_next_save() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        // The old copy can't be removed, so it is stale: the move is saved, but later saves and sends are refused.
        let ctl = move_plain_draft(&fake, false);
        assert!(ctl.view().notice.contains("couldn't be removed"));
        let mut data = ctl.view().compose;
        data.body = "Second save".to_owned();
        ctl.compose_save(data);
        assert!(ctl.view().compose.error.contains("still being removed"));
        assert_eq!(fake.paths("PUT", "/inboxes/b/drafts/d1").len(), 1);
    }

    // --- Contacts, invites and events ----------------------------------------------------------------------------

    fn no_contacts(fake: &Fake) {
        fake.ok(
            "GET",
            "/inboxes/a/contacts?",
            serde_json::json!({ "contacts": [] }),
        );
    }

    #[test]
    fn recipient_edit_suggests_from_the_last_address_and_keeps_the_text() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.ok(
            "GET",
            "/inboxes/a/contacts?q=ali&limit=5",
            serde_json::json!({ "contacts": [{ "address": "alice@x.test", "name": "Alice", "saved": true }] }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.recipient_edited("to", "x@ext.test, ali");
        let view = ctl.view();
        assert_eq!(view.suggestions_field, "to");
        assert_eq!(view.suggestions.len(), 1);
        assert_eq!(view.suggestions[0].address, "alice@x.test");
        assert!(view.suggestions[0].saved);
        // Typing is never written back over the user's text.
        assert_eq!(view.compose.to, "");
    }

    #[test]
    fn a_stale_suggestion_reply_is_ignored() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.answer("GET", "/inboxes/a/contacts?q=ab&limit=5", Answer::Hold);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.recipient_edited("to", "ab");
        ctl.recipient_edited("to", "");
        fake.release(
            "GET",
            "/inboxes/a/contacts?q=ab",
            Ok(serde_json::json!({ "contacts": [{ "address": "abe@x.test", "name": "", "saved": false }] })),
        );
        assert!(ctl.view().suggestions.is_empty());
    }

    #[test]
    fn picking_a_suggestion_replaces_only_the_unfinished_address() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let typed = "\"Doe, Jane\" <j@x.test>, ali";
        ctl.recipient_edited("to", typed);
        ctl.suggestion_picked("to", "alice@x.test");
        let view = ctl.view();
        assert_eq!(view.compose.to, "\"Doe, Jane\" <j@x.test>, alice@x.test");
        assert!(view.suggestions.is_empty());
    }

    #[test]
    fn contacts_load_save_and_delete() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.ok(
            "PUT",
            "/inboxes/a/contacts",
            serde_json::json!({ "contact": {} }),
        );
        fake.ok(
            "DELETE",
            "/inboxes/a/contacts",
            serde_json::json!({ "ok": true }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.contacts_requested();
        assert!(ctl.view().contacts_open);
        ctl.contact_saved("new@x.test", "New Person");
        let saved = fake.bodies("PUT", "/inboxes/a/contacts");
        assert_eq!(saved[0]["address"], "new@x.test");
        assert_eq!(saved[0]["name"], "New Person");
        ctl.contact_deleted("new@x.test");
        assert_eq!(
            fake.bodies("DELETE", "/inboxes/a/contacts")[0]["address"],
            "new@x.test"
        );
        ctl.contacts_closed();
        assert!(!ctl.view().contacts_open);
    }

    #[test]
    fn a_bad_contact_address_is_refused_without_a_request() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.contact_saved("nope", "");
        assert_eq!(ctl.view().contacts_error, "Enter a valid email address.");
        assert!(fake.bodies("PUT", "/inboxes/a/contacts").is_empty());
    }

    #[test]
    fn sender_saved_adds_the_message_sender() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.ok(
            "PUT",
            "/inboxes/a/contacts",
            serde_json::json!({ "contact": {} }),
        );
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["from"] = serde_json::json!({ "name": "Xavier", "address": "x@ext.test" });
        one_thread(&fake, serde_json::json!([message]));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.sender_saved("m1");
        let saved = fake.bodies("PUT", "/inboxes/a/contacts");
        assert_eq!(saved[0]["address"], "x@ext.test");
        assert_eq!(saved[0]["name"], "Xavier");
    }

    fn invite_json(method: &str, my_status: Value, via_send_as: bool) -> Value {
        serde_json::json!({ "invite": {
            "method": method,
            "uid": "u1",
            "sequence": 0,
            "recurrenceKey": "u1",
            "summary": "Standup",
            "location": "Room 4",
            "organizer": { "address": "boss@ext.test", "name": "Boss" },
            "attendees": [{ "address": "me@own.test" }, { "address": "z@ext.test", "name": "Zed" }],
            "start": { "kind": "utc", "utc": "2026-01-02T10:00:00Z" },
            "end": { "kind": "utc", "utc": "2026-01-02T10:30:00Z" },
            "rrule": "FREQ=DAILY",
            "myStatus": my_status,
            "invitedViaSendAs": via_send_as,
            "attendee": "me@own.test"
        }})
    }

    /// A thread with two messages, `m1` and `m2`, and the given calendar flags.
    fn calendar_thread(fake: &Fake, first_is_calendar: bool, second_is_calendar: bool) {
        let mut m1 = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        m1["calendar"] = serde_json::json!(first_is_calendar);
        m1["date"] = serde_json::json!(1000);
        let mut m2 = message_json("m2", "<m2@ext>", serde_json::json!([]), true);
        m2["calendar"] = serde_json::json!(second_is_calendar);
        m2["date"] = serde_json::json!(2000);
        one_thread(fake, serde_json::json!([m1, m2]));
    }

    #[test]
    fn the_invite_loads_from_the_newest_calendar_message_only() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        calendar_thread(&fake, true, false);
        fake.ok(
            "GET",
            "/inboxes/a/messages/m1/invite",
            invite_json("REQUEST", Value::Null, true),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        // m2 has no calendar part, so the card is for m1.
        assert_eq!(fake.paths("GET", "/inboxes/a/messages/").len(), 1);
        let view = ctl.view();
        assert_eq!(view.invite.message_id, "m1");
        assert_eq!(view.invite.title, "Standup");
        assert_eq!(view.invite.organizer, "Boss");
        assert_eq!(view.invite.attendees, "me@own.test, Zed");
        assert!(view.invite.when.starts_with('T'));
        assert!(view.invite.can_reply);
    }

    #[test]
    fn no_invite_is_loaded_without_a_calendar_message() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        calendar_thread(&fake, false, false);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        assert!(fake.paths("GET", "/inboxes/a/messages/").is_empty());
        assert!(ctl.view().invite.message_id.is_empty());
    }

    #[test]
    fn invite_times_show_zone_free_values_exactly_as_given() {
        let format_time = |ms: f64| format!("T{}", ms as i64);
        let parse =
            |json: Value| -> InviteRecord { serde_json::from_value(json).expect("invite parses") };
        let floating = parse(
            serde_json::json!({ "start": { "kind": "floating", "local": "2026-01-02 10:00" } }),
        );
        assert_eq!(
            invite_view(&floating, "m", true, &format_time).when,
            "2026-01-02 10:00"
        );
        let all_day =
            parse(serde_json::json!({ "start": { "kind": "date", "date": "2026-01-02" } }));
        assert_eq!(
            invite_view(&all_day, "m", true, &format_time).when,
            "2026-01-02"
        );
        let unknown = parse(
            serde_json::json!({ "start": { "kind": "unresolved_tzid", "tzid": "Windows Std", "local": "2026-01-02 10:00" } }),
        );
        assert_eq!(
            invite_view(&unknown, "m", true, &format_time).when,
            "2026-01-02 10:00 (Windows Std)"
        );
        let instant =
            parse(serde_json::json!({ "start": { "kind": "utc", "utc": "1970-01-01T00:16:40Z" } }));
        assert_eq!(
            invite_view(&instant, "m", true, &format_time).when,
            "T1000000"
        );
    }

    #[test]
    fn cannot_reply_when_sending_is_off_cancelled_or_not_invited() {
        let fake_record = |method: &str, via: bool| -> InviteRecord {
            serde_json::from_value(invite_json(method, Value::Null, via)["invite"].clone())
                .expect("invite parses")
        };
        let format_time = |ms: f64| format!("T{}", ms as i64);
        assert!(invite_view(&fake_record("REQUEST", true), "m", true, &format_time).can_reply);
        assert!(!invite_view(&fake_record("REQUEST", true), "m", false, &format_time).can_reply);
        assert!(!invite_view(&fake_record("REQUEST", false), "m", true, &format_time).can_reply);
        let cancelled = invite_view(&fake_record("CANCEL", true), "m", true, &format_time);
        assert!(cancelled.cancelled);
        assert!(!cancelled.can_reply);
    }

    #[test]
    fn replying_sends_the_status_and_records_it() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        calendar_thread(&fake, false, true);
        fake.ok(
            "GET",
            "/inboxes/a/messages/m2/invite",
            invite_json("REQUEST", Value::Null, true),
        );
        fake.ok(
            "POST",
            "/inboxes/a/messages/m2/rsvp",
            serde_json::json!({ "status": "ACCEPTED" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.invite_replied("m2", "accepted");
        assert_eq!(
            fake.bodies("POST", "/inboxes/a/messages/m2/rsvp")[0]["status"],
            "ACCEPTED"
        );
        let view = ctl.view();
        assert_eq!(view.invite.status, "accepted");
        assert!(!view.invite.sending);
    }

    #[test]
    fn a_cancelled_invite_reply_explains_and_stops_replies() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        calendar_thread(&fake, false, true);
        fake.ok(
            "GET",
            "/inboxes/a/messages/m2/invite",
            invite_json("REQUEST", Value::Null, true),
        );
        fake.fail_code(
            "POST",
            "/inboxes/a/messages/m2/rsvp",
            409,
            "cancel_not_replyable",
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.invite_replied("m2", "declined");
        let view = ctl.view();
        assert!(view.invite.note.contains("cancelled"));
        assert!(!view.invite.can_reply);
    }

    #[test]
    fn invite_download_gives_the_ics_bytes() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        let got = Arc::new(Mutex::new(None::<(String, Vec<u8>)>));
        let sink = got.clone();
        ctl.invite_download(
            "m2",
            Box::new(move |result| {
                *sink.lock().unwrap() = result.ok();
            }),
        );
        let (name, bytes) = got.lock().unwrap().clone().expect("download finished");
        assert_eq!(name, "invite.ics");
        assert_eq!(bytes, b"file-bytes".to_vec());
        assert_eq!(
            fake.paths("DOWNLOAD", "/inboxes/a/messages/m2/calendar")
                .len(),
            1
        );
    }

    #[test]
    fn an_event_is_sent_with_utc_times() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.ok(
            "POST",
            "/inboxes/a/invites",
            serde_json::json!({ "uid": "u", "messageId": "<i>", "id": "i" }),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.event_requested();
        let draft = MailEventDraft {
            title: "Planning".to_owned(),
            to: "x@ext.test".to_owned(),
            ..Default::default()
        };
        ctl.event_send(draft, 1_000_000.0, 1_000_000.0 + 3_600_000.0);
        let sent = fake.bodies("POST", "/inboxes/a/invites");
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["summary"], "Planning");
        assert_eq!(sent[0]["start"], "1970-01-01T00:16:40Z");
        assert_eq!(sent[0]["end"], "1970-01-01T01:16:40Z");
        assert_eq!(sent[0]["from"]["address"], "me@own.test");
        let view = ctl.view();
        assert!(!view.event_open);
        assert_eq!(view.notice, "Invitation sent.");
    }

    #[test]
    fn a_failed_event_keeps_the_form_with_what_the_user_entered() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.fail_code("POST", "/inboxes/a/invites", 502, "send_failed");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.event_requested();
        let draft = MailEventDraft {
            title: "Planning".to_owned(),
            location: "Room 4".to_owned(),
            to: "x@ext.test".to_owned(),
            ..Default::default()
        };
        ctl.event_send(draft, 1_000_000.0, 2_000_000.0);
        let view = ctl.view();
        assert!(view.event_open);
        assert_eq!(view.event.title, "Planning");
        assert_eq!(view.event.location, "Room 4");
        assert_eq!(view.event.to, "x@ext.test");
        assert!(!view.event.sending);
        assert!(view.event.error.contains("didn't reach everyone"));
    }

    #[test]
    fn an_event_that_ends_before_it_starts_is_refused() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.event_requested();
        let draft = MailEventDraft {
            title: "Planning".to_owned(),
            to: "x@ext.test".to_owned(),
            ..Default::default()
        };
        ctl.event_send(draft, 2_000_000.0, 1_000_000.0);
        assert_eq!(ctl.view().event.error, "The end must be after the start.");
        assert!(fake.bodies("POST", "/inboxes/a/invites").is_empty());
    }

    #[test]
    fn changing_inbox_clears_the_event_form_and_the_card() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.event_requested();
        ctl.inbox_picked("b");
        assert!(!ctl.view().event_open);
        assert!(ctl.view().invite.message_id.is_empty());
    }

    #[test]
    fn reset_clears_everything_and_makes_replies_in_flight_stale() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        fake.answer("GET", "/inboxes/a/threads?", Answer::Hold);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.reset();
        let view = ctl.view();
        assert_eq!(view.state, "loading");
        assert!(view.inboxes.is_empty());
        fake.release("GET", "/inboxes/a/threads?", Ok(thread_list_json("late")));
        assert!(ctl.view().threads.is_empty());
    }

    #[test]
    fn iso_times_round_trip() {
        assert_eq!(iso_utc(0.0), "1970-01-01T00:00:00Z");
        assert_eq!(parse_iso_utc("1970-01-01T00:16:40Z"), Some(1_000_000.0));
        let ms = parse_iso_utc("2026-01-02T10:00:00Z").expect("parses");
        assert_eq!(iso_utc(ms), "2026-01-02T10:00:00Z");
        assert_eq!(parse_iso_utc("not a date"), None);
    }

    #[test]
    fn replace_last_entry_keeps_quoted_commas() {
        assert_eq!(
            replace_last_entry("\"Doe, Jane\" <j@x.test>; bo", "bob@x.test"),
            "\"Doe, Jane\" <j@x.test>; bob@x.test"
        );
        assert_eq!(last_entry("\"Doe, Jane\" <j@x.test>, bo"), "bo");
    }

    // --- Delivered-to, promote, original download, limits and notices --------------------------------------------

    #[test]
    fn delivered_to_is_read_and_incomplete_is_not_set_by_the_server() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["deliveredTo"] = serde_json::json!(["hello@own.test"]);
        one_thread(&fake, serde_json::json!([message]));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        let row = &ctl.view().messages[0];
        assert_eq!(row.delivered_to, vec!["hello@own.test".to_owned()]);
        assert!(!row.incomplete);
    }

    /// A thread delivered to `hello@own.test`, which the user can promote.
    fn delivered_thread(fake: &Fake) {
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["deliveredTo"] = serde_json::json!(["hello@own.test"]);
        one_thread(fake, serde_json::json!([message]));
    }

    #[test]
    fn promote_refuses_an_address_the_thread_was_not_delivered_to() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        delivered_thread(&fake);
        fake.ok(
            "POST",
            "/registry/promote",
            serde_json::json!({ "inbox": {} }),
        );
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.promote_requested("hello@own.test");
        assert!(ctl.view().promote_open);
        ctl.promote_submit("nope@own.test", "");
        assert!(ctl.view().promote_error.contains("delivered to"));
        assert!(fake.bodies("POST", "/registry/promote").is_empty());
    }

    #[test]
    fn promote_success_closes_reloads_and_keeps_the_catchall_selected() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        delivered_thread(&fake);
        fake.ok(
            "POST",
            "/registry/promote",
            serde_json::json!({ "inbox": {} }),
        );
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.promote_requested("hello@own.test");
        ctl.promote_submit("hello@own.test", "Hello");
        let posted = fake.bodies("POST", "/registry/promote");
        assert_eq!(posted.len(), 1);
        assert_eq!(
            posted[0],
            serde_json::json!({ "address": "hello@own.test", "displayName": "Hello" })
        );
        let view = ctl.view();
        assert!(!view.promote_open);
        assert!(!view.promoting);
        assert_eq!(view.notice, "That address has its own inbox now.");
        let inbox_loads = fake
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, p, _)| m == "GET" && p == "/inboxes")
            .count();
        assert_eq!(inbox_loads, 2);
    }

    #[test]
    fn promote_failure_keeps_the_dialog_open_with_a_clear_error() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        delivered_thread(&fake);
        fake.fail_code("POST", "/registry/promote", 409, "address_exists");
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.promote_requested("hello@own.test");
        ctl.promote_submit("hello@own.test", "");
        let view = ctl.view();
        assert!(view.promote_open);
        assert!(!view.promoting);
        assert_eq!(view.promote_error, "That address already has an inbox.");
    }

    #[test]
    fn original_download_names_the_eml_file_safely() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let mut message = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        message["subject"] = serde_json::json!("Hi/There: <notes>");
        one_thread(&fake, serde_json::json!([message]));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        let got = Arc::new(Mutex::new(None::<(String, Vec<u8>)>));
        let sink = got.clone();
        ctl.original_download(
            "m1",
            Box::new(move |result| {
                *sink.lock().unwrap() = result.ok();
            }),
        );
        let (name, bytes) = got.lock().unwrap().clone().expect("download finished");
        assert_eq!(name, "HiThere notes.eml");
        assert!(!name.contains('/') && !name.contains('<') && !name.contains(':'));
        assert_eq!(bytes, b"file-bytes".to_vec());
        assert_eq!(
            fake.paths("DOWNLOAD", "/inboxes/a/messages/m1/raw").len(),
            1
        );
    }

    #[test]
    fn a_subject_over_998_characters_is_refused_before_sending() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let long = "x".repeat(999);
        ctl.compose_send(compose("x@ext.test", &long, "hi"));
        assert_eq!(
            ctl.view().compose.error,
            "The subject can be at most 998 characters."
        );
        assert!(fake.bodies("POST", "/inboxes/a/send").is_empty());
        assert!(fake.paths("PUT", "/inboxes/a/drafts/").is_empty());
    }

    #[test]
    fn more_than_50_distinct_recipients_are_refused() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let many: Vec<String> = (0..51).map(|i| format!("r{i}@x.test")).collect();
        ctl.compose_send(compose(&many.join(", "), "Hi", "hi"));
        assert_eq!(
            ctl.view().compose.error,
            "A message can go to at most 50 recipients."
        );
        assert!(fake.paths("PUT", "/inboxes/a/drafts/").is_empty());
    }

    #[test]
    fn attachments_are_counted_against_the_raw_total_as_they_are_added() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.answer("UPLOAD", "/inboxes/a/attachments", Answer::Hold);
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        let nine_mib = 9 * 1024 * 1024;
        ctl.attach_file("one.bin", "application/octet-stream", vec![0u8; nine_mib]);
        ctl.attach_file("two.bin", "application/octet-stream", vec![0u8; nine_mib]);
        assert_eq!(fake.paths("UPLOAD", "/inboxes/a/attachments").len(), 2);
        ctl.attach_file("three.bin", "application/octet-stream", vec![0u8; 1024]);
        assert_eq!(
            ctl.view().compose.error,
            "The attachments together can't exceed 18 MB."
        );
        assert_eq!(fake.paths("UPLOAD", "/inboxes/a/attachments").len(), 2);
    }

    #[test]
    fn server_attachment_and_cloudflare_codes_become_clear_messages() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.fail_code("POST", "/inboxes/a/send", 400, "too_many_attachments");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "hi"));
        assert_eq!(
            ctl.view().compose.error,
            "A message can have at most 32 attachments."
        );
    }

    #[test]
    fn an_account_without_workers_paid_is_told_so() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.fail_failed_recipient("POST", "/inboxes/a/send", "E_RECIPIENT_PLAN_RESTRICTED");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "hi"));
        assert!(ctl.view().compose.error.contains("needs Workers Paid"));
    }

    #[test]
    fn an_unconfigured_sending_domain_is_named() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        fake.fail_failed_recipient("POST", "/inboxes/a/send", "E_SENDER_DOMAIN_NOT_CONFIGURED");
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "hi"));
        assert!(
            ctl.view()
                .compose
                .error
                .contains("set up for sending in Cloudflare")
        );
    }

    #[test]
    fn notify_shows_the_text_as_a_notice() {
        let fake = Arc::new(Fake::default());
        let (ctl, _) = controller(&fake, false);
        ctl.notify("Couldn't open that file.");
        assert_eq!(ctl.view().notice, "Couldn't open that file.");
    }

    // --- Processing marker, details, reprocess and the promote display name ------------------------------------

    #[test]
    fn a_processing_marker_sets_incomplete_and_shows_still_processing() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        let mut failed = message_json("m1", "<m1@ext>", serde_json::json!([]), true);
        failed["processing"] = serde_json::json!("failed");
        let mut pending = message_json("m2", "<m2@ext>", serde_json::json!([]), true);
        pending["processing"] = serde_json::json!("pending");
        pending["textBody"] = serde_json::json!("");
        pending["date"] = serde_json::json!(2000);
        one_thread(&fake, serde_json::json!([failed, pending]));
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        let view = ctl.view();
        assert!(view.messages[0].incomplete);
        assert_eq!(view.messages[0].body, "first line");
        assert!(!view.messages[1].incomplete);
        assert_eq!(view.messages[1].body, "Still processing…");
    }

    #[test]
    fn a_changed_event_reloads_the_open_thread_and_keeps_the_draft_reply() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        one_thread(
            &fake,
            serde_json::json!([message_json("m1", "<m1@ext>", serde_json::json!([]), true)]),
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.compose_new();
        ctl.on_event(r#"{"type":"changed","inboxId":"a"}"#);
        assert_eq!(fake.paths("GET", "/inboxes/a/threads/t1").len(), 2);
        let view = ctl.view();
        assert_eq!(view.thread_id, "t1");
        assert!(view.compose_open);
    }

    #[test]
    fn the_failed_recipient_code_is_read_from_details_not_the_message_text() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        // The code is only in the message text, so it is not read and the text is shown as it is.
        fake.fail(
            "POST",
            "/inboxes/a/send",
            502,
            "E_RECIPIENT_PLAN_RESTRICTED",
        );
        let (ctl, _) = controller(&fake, false);
        ctl.opened();
        ctl.compose_new();
        ctl.compose_send(compose("x@ext.test", "Hi", "hi"));
        assert_eq!(ctl.view().compose.error, "E_RECIPIENT_PLAN_RESTRICTED");
    }

    #[test]
    fn with_details_attaches_the_parsed_body() {
        let error = MailError::new(Some(502), Some("send_failed"), "send_failed").with_details(
            serde_json::json!({ "failed": [{ "address": "x@ext.test", "error": "E_X" }] }),
        );
        assert_eq!(error.status, Some(502));
        assert_eq!(first_failed_code(&error), Some("E_X".to_owned()));
        assert!(MailError::new(None, None, "m").details.is_none());
    }

    #[test]
    fn promote_sends_the_display_name_when_one_is_given() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        delivered_thread(&fake);
        fake.ok(
            "POST",
            "/registry/promote",
            serde_json::json!({ "inbox": {} }),
        );
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.promote_submit("hello@own.test", "  Hello  ");
        let posted = fake.bodies("POST", "/registry/promote");
        assert_eq!(posted[0]["address"], "hello@own.test");
        assert_eq!(posted[0]["displayName"], "Hello");
    }

    #[test]
    fn promote_omits_the_display_name_when_none_is_given() {
        let fake = Arc::new(Fake::default());
        standard(&fake);
        no_contacts(&fake);
        delivered_thread(&fake);
        fake.ok(
            "POST",
            "/registry/promote",
            serde_json::json!({ "inbox": {} }),
        );
        let (ctl, _) = controller(&fake, true);
        ctl.opened();
        ctl.thread_picked("t1");
        ctl.promote_submit("hello@own.test", "");
        let posted = fake.bodies("POST", "/registry/promote");
        assert!(posted[0].get("displayName").is_none());
    }

    // --- E. Markdown and HTML safety -----------------------------------------------------------------------------

    #[test]
    fn markdown_renders_emphasis_and_lists() {
        assert_eq!(
            markdown_to_html("**bold** and *it*"),
            "<p><strong>bold</strong> and <em>it</em></p>"
        );
        assert_eq!(
            markdown_to_html("- one\n- two"),
            "<ul><li>one</li><li>two</li></ul>"
        );
        assert_eq!(
            markdown_to_html("1. first\n2. second"),
            "<ol><li>first</li><li>second</li></ol>"
        );
    }

    #[test]
    fn markdown_escapes_injected_html() {
        let html = markdown_to_html("<script>alert(1)</script> <img src=x onerror=alert(2)>");
        assert!(!html.contains("<script>"));
        assert!(!html.contains("<img"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn markdown_links_allow_only_http_https_and_mailto() {
        let ok = markdown_to_html("[site](https://example.test/a)");
        assert!(
            ok.contains(r#"<a href="https://example.test/a" rel="noopener noreferrer">site</a>"#)
        );
        let js = markdown_to_html("[click](javascript:alert(1))");
        assert!(!js.contains("href"));
        assert!(!js.contains("javascript:"));
        assert!(js.contains("click"));
        let mail = markdown_to_html("[me](mailto:me@own.test)");
        assert!(mail.contains(r#"href="mailto:me@own.test""#));
    }

    #[test]
    fn markdown_link_urls_cannot_break_out_of_the_attribute() {
        let html = markdown_to_html(r#"[x](https://a.test/"onmouseover="alert(1))"#);
        assert!(!html.contains(r#"href="https://a.test/""#));
        assert!(html.contains("&quot;"));
    }
}
