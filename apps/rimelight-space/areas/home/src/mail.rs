//! Home > Mail (`/mail`): the shared Mail page (`packages/mail_ui`) wired to Space.
//!
//! The page's logic is the shared [`mail_ui::MailController`]. This module supplies its pieces for Space:
//! - [`SpaceTransport`]: the controller's HTTP through `space_client` under `/v1/mail` (JSON, the multipart upload of the
//!   file part `file`, and the binary download), with the session and its 401 handling from [`DataSource::fetch`];
//! - the window side: [`MailWindow`], which the app's `wire_mail!` implements for the generated window (it maps
//!   `MailView` onto the Slint `MailState` global);
//! - the session: [`MailPage::started`] and [`MailPage::ended`], called by the session driver on sign-in and sign-out.
//!   A sign-out or a user switch drops the controller and clears the window. Every result is tagged with the session's
//!   epoch, so a late reply from an old session never reaches the window.
//!
//! The list refreshes every [`REFRESH`] while a session exists. Live events, file pickers, previews and OS notifications come
//! in the next stage; their callbacks show [`NEXT_STAGE`] for now.
//!
//! Everything here runs on the UI thread, except the transport's requests and the controller's callbacks, which the
//! controller may call from the worker. Those reach the window through [`ui_thread`].

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mail_ui::{
    MailComposeData, MailController, MailError, MailEventDraft, MailNotification, MailTransport,
    MailView,
};
use rimelight_platform::{OsNotification, show_notification};
use serde_json::Value;
use slint::{ComponentHandle, Timer, TimerMode, Weak};

/// The Windows app id that notifications use (the Start menu shortcut's AUMID, `velopack.<PackId>`).
pub const NOTIFICATION_APP_ID: &str = "velopack.RimelightSpace";
use space_client::api::{ApiClient, MailCallError, Method};
use space_client::error::ClientError;
use space_client::mail_live::{MailGuard, MailLive, MailLiveEvent, MailSink, Stamp};
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource, error_text, ui_thread};

/// How often the list reloads while the user is signed in.
pub const REFRESH: Duration = Duration::from_secs(60);

/// The notice for the parts of Mail that come in the next stage (file pickers, previews, saving a download).
pub const NEXT_STAGE: &str = "This part of Mail comes in the next update.";

/// Gets a downloaded attachment's name and bytes, or the error text.
pub type AttachmentDone = Box<dyn FnOnce(Result<(String, Vec<u8>), String>) + Send>;

/// The fields of the window that the controller changed since the last draw. A field is set only when its flag is true, so
/// a view refresh never overwrites text the user is typing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pushed {
    pub compose: bool,
    pub search: bool,
    pub create: bool,
    pub signature: bool,
    pub event: bool,
    pub contacts_search: bool,
    pub promote: bool,
}

/// What the window reports. Each variant is one Slint callback of `MailState`.
#[derive(Debug, Clone, PartialEq)]
pub enum MailEvent {
    Opened,
    Retry,
    InboxPicked(String),
    FolderPicked(String),
    SearchChanged(String),
    ThreadPicked(String),
    ThreadClosed,
    ThreadArchived,
    ThreadTrashed,
    StarToggled(String, bool),
    Reply(bool),
    Forward,
    AttachmentOpened(String, String),
    ComposeNew,
    ComposeClosed,
    ComposeSend,
    ComposeSave,
    CreateNew,
    CreateClosed,
    CreateSubmit,
    DeleteInbox,
    DeleteCancelled,
    DeleteConfirmed,
    NoticeDismissed,
    LoadMore,
    Refresh,
    ComposeAttach,
    ComposeAttachmentRemoved(String),
    ComposeSchedule(String),
    ComposeSchedulePreset(i32),
    ScheduleCancelled(String),
    SettingsRequested,
    SettingsClosed,
    SignatureSaved(String),
    LabelAdded(String, String),
    LabelDeleted(String),
    BlockAdded(String),
    BlockDeleted(String),
    LabelToggled(String),
    LabelPicked(String),
    ComposeFromChanged(i32),
    ComposeFormat(String, i32, i32),
    /// A stage-2 feature (contacts, invites, previews, event and promote dialogs, saving a download). It shows the notice.
    NextStage,
    EventRequested,
    EventClosed,
    EventSent,
    ContactsRequested,
    ContactsClosed,
    ContactsSearchChanged(String),
    ContactSaved(String, String),
    ContactDeleted(String),
    RecipientEdited(String, String),
    SuggestionPicked(String, String),
    SenderSaved(String),
    InviteReplied(String, String),
    InviteDownloaded(String),
    OriginalDownloaded(String),
    PromoteRequested(String),
    PromoteClosed,
    PromoteSubmitted,
}

/// The window side of the Mail page. `wire_mail!` implements it for the generated window.
pub trait MailWindow: ComponentHandle + 'static {
    /// Draws the view. The fields named by `pushed` are set; the others keep what the user has typed.
    fn show_view(&self, view: &MailView, pushed: Pushed);
    /// The compose dialog's fields, as the user has them.
    fn read_compose(&self) -> MailComposeData;
    /// Sets the whole compose draft (the body and the other fields together).
    fn write_compose(&self, data: &MailComposeData);
    /// The create-inbox dialog's address and display name, as the user has them.
    fn read_create(&self) -> (String, String);
    /// Sets the body's selection (UTF-8 byte offsets).
    fn show_compose_selection(&self, start: i32, end: i32);
    /// Asks the compose body to take the selection. Called last, after the draft and the selection are set.
    fn request_compose_select(&self);
    /// The New event dialog's fields, as the user has them.
    fn read_event(&self) -> MailEventDraft;
    /// Sets the whole event draft (used to show an error the user can read; the typed fields are kept in it).
    fn write_event(&self, draft: &MailEventDraft);
    /// The promote dialog's address and name, as the user has them.
    fn read_promote(&self) -> (String, String);
    /// Shows an inline notice.
    fn show_notice(&self, text: &str);
    /// Brings the window to the front and gives it focus (a notification's click).
    fn focus_window(&self);
    /// Shows the Mail route in the active page (a notification's click).
    fn navigate_to_mail(&self);
    /// Calls `f` for each event the window reports.
    fn on_event(&self, f: impl Fn(MailEvent) + 'static);
}

/// The session hooks the session driver and the quick action call. Implemented by [`MailPage`].
pub trait MailSession {
    /// Downloads an attachment of the open conversation. False when there is no session.
    fn download_attachment(&self, message_id: &str, id: &str, done: AttachmentDone) -> bool;
    /// A session began (sign-in or a user switch): a new controller loads the mailbox.
    fn started(&self);
    /// The session ended (sign-out): the controller is dropped and the window is cleared.
    fn ended(&self);
    /// The quick action's "New Email": opens a blank compose once. Waits for a session when there is none.
    fn compose_new_requested(&self);
}

thread_local! {
    /// The page the session hooks reach. Set by [`install`] on the UI thread.
    static PAGE: RefCell<Option<Rc<dyn MailSession>>> = const { RefCell::new(None) };
}

/// Installs the page the session hooks drive. The app calls it once, after [`wire`].
pub fn install(page: Rc<dyn MailSession>) {
    PAGE.with(|slot| *slot.borrow_mut() = Some(page));
}

/// The session began (sign-in). Called by the session driver on the UI thread.
pub fn session_started() {
    if let Some(page) = current() {
        page.started();
    }
}

/// The session ended (sign-out). Called by the session driver on the UI thread.
pub fn session_ended() {
    if let Some(page) = current() {
        page.ended();
    }
}

/// The quick action's "New Email". Called on the UI thread.
pub fn compose_new_requested() {
    if let Some(page) = current() {
        page.compose_new_requested();
    }
}

/// Downloads an attachment of the open conversation (the attachment preview calls it).
pub fn download_attachment(message_id: &str, id: &str, done: AttachmentDone) -> bool {
    current().is_some_and(|page| page.download_attachment(message_id, id, done))
}

fn current() -> Option<Rc<dyn MailSession>> {
    PAGE.with(|slot| slot.borrow().clone())
}

/// A live session: the controller and what it needs to draw. Dropped at sign-out.
struct Live {
    controller: MailController,
    /// The controller, for the window's `on_change`. Cleared at sign-out, which breaks the reference cycle.
    slot: Arc<Mutex<Option<MailController>>>,
    /// The 60-second refresh. Dropping it stops it.
    _refresh: Timer,
    /// The live socket for this session. Dropping it closes the socket.
    _socket: Option<MailLive>,
}

/// The values last drawn. A field is pushed again only when the controller's value differs.
#[derive(Default)]
struct Last {
    compose: Option<MailComposeData>,
    search: Option<String>,
    create: Option<(String, String)>,
    signature: Option<String>,
    event: Option<MailEventDraft>,
    contacts_search: Option<String>,
    promote: Option<(String, String)>,
}

/// The Mail page: the window, the data slot and the live session. Built by [`wire`].
pub struct MailPage<W: MailWindow> {
    ui: Weak<W>,
    data: DataCell,
    /// Bumped at each session start and end. A result from an older epoch is ignored.
    epoch: Arc<AtomicU64>,
    live: RefCell<Option<Live>>,
    /// A "New Email" picked while there is no session: the compose opens when one starts.
    pending_compose: Cell<bool>,
}

/// Wires the page's events on the window. `data` is the slot the session driver fills.
pub fn wire<W: MailWindow>(ui: &W, data: DataCell) -> Rc<MailPage<W>> {
    let page = Rc::new(MailPage {
        ui: ui.as_weak(),
        data,
        epoch: Arc::new(AtomicU64::new(0)),
        live: RefCell::new(None),
        pending_compose: Cell::new(false),
    });
    let target = page.clone();
    ui.on_event(move |event| target.handle(event));
    page
}

impl<W: MailWindow> MailPage<W> {
    fn controller(&self) -> Option<MailController> {
        self.live
            .borrow()
            .as_ref()
            .map(|live| live.controller.clone())
    }

    /// Routes one window event. Events the controller does not cover show [`NEXT_STAGE`] or edit the draft here.
    fn handle(&self, event: MailEvent) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        match &event {
            MailEvent::ComposeFormat(kind, anchor, cursor) => {
                // The format is applied here, then the draft and the selection are set, and the selection is requested last.
                let mut data = ui.read_compose();
                let (body, start, end) = mail_ui::format_selection(
                    &data.body,
                    kind,
                    usize::try_from(*anchor).unwrap_or(0),
                    usize::try_from(*cursor).unwrap_or(0),
                );
                data.body = body;
                ui.write_compose(&data);
                ui.show_compose_selection(
                    i32::try_from(start).unwrap_or(i32::MAX),
                    i32::try_from(end).unwrap_or(i32::MAX),
                );
                ui.request_compose_select();
                return;
            }
            MailEvent::ComposeFromChanged(index) => {
                // The controller keeps the typed fields and changes only the From index (and the signature, when unedited).
                // Without a session there is no controller, so only the Select's value changes.
                let mut data = ui.read_compose();
                match self.controller() {
                    Some(controller) => controller.compose_from_changed(*index, data),
                    None => {
                        data.from_index = *index;
                        ui.write_compose(&data);
                    }
                }
                return;
            }
            MailEvent::NextStage => {
                ui.show_notice(NEXT_STAGE);
                return;
            }
            _ => {}
        }
        let Some(controller) = self.controller() else {
            return;
        };
        match event {
            MailEvent::Opened => controller.opened(),
            MailEvent::Retry => controller.retry(),
            MailEvent::InboxPicked(id) => controller.inbox_picked(&id),
            MailEvent::FolderPicked(id) => controller.folder_picked(&id),
            MailEvent::SearchChanged(text) => controller.search_changed(&text),
            MailEvent::ThreadPicked(id) => controller.thread_picked(&id),
            MailEvent::ThreadClosed => controller.thread_closed(),
            MailEvent::ThreadArchived => controller.thread_archived(),
            MailEvent::ThreadTrashed => controller.thread_trashed(),
            MailEvent::StarToggled(id, starred) => controller.star_toggled(&id, starred),
            MailEvent::Reply(all) => controller.reply(all),
            MailEvent::Forward => controller.forward(),
            MailEvent::ComposeNew => controller.compose_new(),
            MailEvent::ComposeClosed => controller.compose_closed(),
            MailEvent::ComposeSend => controller.compose_send(ui.read_compose()),
            MailEvent::ComposeSave => controller.compose_save(ui.read_compose()),
            MailEvent::ComposeSchedule(text) => match parse_local(&text) {
                Some(at_ms) => controller.compose_schedule(ui.read_compose(), at_ms),
                None => compose_error(
                    &ui,
                    "Enter the send time as YYYY-MM-DD HH:MM, in your local time.",
                ),
            },
            MailEvent::ComposeSchedulePreset(preset) => match preset_ms(preset) {
                Some(at_ms) => controller.compose_schedule(ui.read_compose(), at_ms),
                None => compose_error(
                    &ui,
                    "The send time could not be worked out. Enter it instead.",
                ),
            },
            MailEvent::ScheduleCancelled(id) => controller.schedule_cancelled(&id),
            MailEvent::CreateNew => controller.create_new(),
            MailEvent::CreateClosed => controller.create_closed(),
            MailEvent::CreateSubmit => {
                let (address, name) = ui.read_create();
                controller.create_submit(&address, &name);
            }
            MailEvent::DeleteInbox => controller.delete_inbox(),
            MailEvent::DeleteCancelled => controller.delete_cancelled(),
            MailEvent::DeleteConfirmed => controller.delete_confirmed(),
            MailEvent::NoticeDismissed => controller.notice_dismissed(),
            MailEvent::LoadMore => controller.load_more(),
            MailEvent::Refresh => controller.refresh(),
            MailEvent::ComposeAttachmentRemoved(id) => controller.compose_attachment_removed(&id),
            MailEvent::SettingsRequested => controller.settings_open(),
            MailEvent::SettingsClosed => controller.settings_closed(),
            MailEvent::SignatureSaved(text) => controller.signature_save(&text),
            MailEvent::LabelAdded(name, color) => controller.label_add(&name, &color),
            MailEvent::LabelDeleted(name) => controller.label_delete(&name),
            MailEvent::BlockAdded(pattern) => controller.block_add(&pattern),
            MailEvent::BlockDeleted(pattern) => controller.block_delete(&pattern),
            MailEvent::LabelToggled(name) => controller.label_toggled(&name),
            MailEvent::LabelPicked(name) => controller.label_picked(&name),
            MailEvent::ComposeAttach => attach_picked(self.ui.clone(), controller),
            MailEvent::AttachmentOpened(message, id) => {
                controller.attachment_opened(&message, &id, save_done(self.ui.clone()))
            }
            MailEvent::InviteDownloaded(message) => {
                controller.invite_download(&message, save_done(self.ui.clone()))
            }
            MailEvent::OriginalDownloaded(message) => {
                controller.original_download(&message, save_done(self.ui.clone()))
            }
            MailEvent::EventRequested => controller.event_requested(),
            MailEvent::EventClosed => controller.event_closed(),
            MailEvent::EventSent => send_event(&ui, &controller),
            MailEvent::ContactsRequested => controller.contacts_requested(),
            MailEvent::ContactsClosed => controller.contacts_closed(),
            MailEvent::ContactsSearchChanged(text) => controller.contacts_search_changed(&text),
            MailEvent::ContactSaved(address, name) => controller.contact_saved(&address, &name),
            MailEvent::ContactDeleted(address) => controller.contact_deleted(&address),
            MailEvent::RecipientEdited(field, text) => controller.recipient_edited(&field, &text),
            MailEvent::SuggestionPicked(field, address) => {
                controller.suggestion_picked(&field, &address)
            }
            MailEvent::SenderSaved(message) => controller.sender_saved(&message),
            MailEvent::InviteReplied(message, status) => {
                controller.invite_replied(&message, &status)
            }
            MailEvent::PromoteRequested(address) => controller.promote_requested(&address),
            MailEvent::PromoteClosed => controller.promote_closed(),
            MailEvent::PromoteSubmitted => {
                let (address, name) = ui.read_promote();
                controller.promote_submit(&address, &name);
            }
            // Handled above, before the controller check.
            MailEvent::ComposeFormat(..)
            | MailEvent::ComposeFromChanged(..)
            | MailEvent::NextStage => {}
        }
    }
}

/// The notice where there is no file dialog (the browser and Android).
pub const NO_FILE_PICKER: &str = "Choosing and saving files is not available on this device yet.";

/// Sends the New event draft. Its start and end are local times (`YYYY-MM-DD HH:MM`). A bad time, or an end that is not
/// after the start, is shown in `event.error` and nothing is sent.
fn send_event<W: MailWindow>(ui: &W, controller: &MailController) {
    let mut draft = ui.read_event();
    let start = parse_local(&draft.start);
    let end = parse_local(&draft.end);
    let problem = match (start, end) {
        (None, _) => Some("Enter the start as YYYY-MM-DD HH:MM, in your local time."),
        (_, None) => Some("Enter the end as YYYY-MM-DD HH:MM, in your local time."),
        (Some(start), Some(end)) if end <= start => Some("The end must be after the start."),
        _ => None,
    };
    if let Some(problem) = problem {
        draft.error = problem.to_owned();
        ui.write_event(&draft);
        return;
    }
    draft.error.clear();
    let (start_ms, end_ms) = (start.unwrap_or_default(), end.unwrap_or_default());
    controller.event_send(draft, start_ms, end_ms);
}

/// Shows a notice on the UI thread (from a worker, when a file dialog or a download ends).
fn show_notice_later<W: MailWindow>(weak: Weak<W>, text: String) {
    ui_thread(&weak, move |ui: &W| ui.show_notice(&text));
}

/// The done callback of a download: the file is saved through a dialog the user answers, or a failure is shown.
fn save_done<W: MailWindow>(weak: Weak<W>) -> mail_ui::DownloadDone {
    Box::new(move |result| match result {
        Ok((name, bytes)) => save_download(weak, name, bytes),
        Err(error) => show_notice_later(weak, error.message),
    })
}

/// A file name the file systems accept: no path, no control or reserved characters, no trailing dot or space, no
/// reserved Windows device name (CON, PRN, AUX, NUL, COM1-9, LPT1-9, with or without an extension), at most 120 characters.
pub fn clean_file_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let kept: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let mut name = kept.trim().trim_end_matches(['.', ' ']).to_owned();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let bytes = stem.as_bytes();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (bytes.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && (b'1'..=b'9').contains(&bytes[3]));
    if device {
        name.insert(0, '_');
    }
    if name.is_empty() {
        name = "file".to_owned();
    }
    name.chars().take(120).collect()
}

/// The MIME type of a file name, from its extension. Anything else is sent as bytes.
pub fn mime_for(name: &str) -> &'static str {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "ics" => "text/calendar",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// Desktop: the user picks a file in a dialog (on a worker thread), its size is checked before it is read, and it is read
/// off the UI thread. The attach happens on the UI thread.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn attach_picked<W: MailWindow>(weak: Weak<W>, controller: MailController) {
    std::thread::spawn(move || {
        let Some(path) = rfd::FileDialog::new().pick_file() else {
            return;
        };
        match read_attachment(&path) {
            Ok((name, mime, bytes)) => {
                let _ = slint::invoke_from_event_loop(move || {
                    controller.attach_file(&name, &mime, bytes)
                });
            }
            Err(message) => show_notice_later(weak, message),
        }
    });
}

/// Reads a picked file for the compose dialog. The size is checked from its metadata before any byte is read, and again
/// after. The messages name no path, so they are safe to show.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn read_attachment(path: &std::path::Path) -> Result<(String, String, Vec<u8>), String> {
    let unreadable = || "The file could not be read.".to_owned();
    let meta = std::fs::metadata(path).map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err("Choose a file, not a folder.".to_owned());
    }
    let max = mail_ui::MAX_ATTACHMENT_BYTES;
    let too_big = || format!("Attachments can be up to {} MB.", max / (1024 * 1024));
    if meta.len() > max {
        return Err(too_big());
    }
    let bytes = std::fs::read(path).map_err(|_| unreadable())?;
    if bytes.len() as u64 > max {
        return Err(too_big());
    }
    let raw = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = clean_file_name(&raw);
    let mime = mime_for(&name).to_owned();
    Ok((name, mime, bytes))
}

/// Desktop: the user chooses where a download is saved. Nothing is opened for them.
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn save_download<W: MailWindow>(weak: Weak<W>, name: String, bytes: Vec<u8>) {
    std::thread::spawn(move || {
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(clean_file_name(&name))
            .save_file()
        else {
            return;
        };
        if std::fs::write(&path, &bytes).is_err() {
            show_notice_later(weak, "The file could not be saved.".to_owned());
        }
    });
}

/// The browser and Android have no file dialog wired here yet: the page says so, and nothing is read or saved.
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn attach_picked<W: MailWindow>(weak: Weak<W>, _controller: MailController) {
    show_notice_later(weak, NO_FILE_PICKER.to_owned());
}

#[cfg(any(target_arch = "wasm32", target_os = "android"))]
fn save_download<W: MailWindow>(weak: Weak<W>, _name: String, _bytes: Vec<u8>) {
    show_notice_later(weak, NO_FILE_PICKER.to_owned());
}

/// Writes an error into the compose dialog, keeping what the user typed.
fn compose_error<W: MailWindow>(ui: &W, message: &str) {
    let mut data = ui.read_compose();
    data.error = message.to_string();
    ui.write_compose(&data);
}

/// The fields of `view` that differ from what was last drawn, and records them as drawn. A field the controller did not change
/// is not pushed, so the window keeps what the user has typed in it.
fn changes(last: &mut Last, view: &MailView) -> Pushed {
    let pushed = Pushed {
        compose: last.compose.as_ref() != Some(&view.compose),
        search: last.search.as_deref() != Some(view.search.as_str()),
        create: last.create.as_ref()
            != Some(&(view.create_address.clone(), view.create_name.clone())),
        signature: last.signature.as_deref() != Some(view.signature_text.as_str()),
        event: last.event.as_ref() != Some(&view.event),
        contacts_search: last.contacts_search.as_deref() != Some(view.contacts_search.as_str()),
        promote: last.promote.as_ref()
            != Some(&(view.promote_address.clone(), view.promote_name.clone())),
    };
    if pushed.event {
        last.event = Some(view.event.clone());
    }
    if pushed.contacts_search {
        last.contacts_search = Some(view.contacts_search.clone());
    }
    if pushed.promote {
        last.promote = Some((view.promote_address.clone(), view.promote_name.clone()));
    }
    if pushed.compose {
        last.compose = Some(view.compose.clone());
    }
    if pushed.search {
        last.search = Some(view.search.clone());
    }
    if pushed.create {
        last.create = Some((view.create_address.clone(), view.create_name.clone()));
    }
    if pushed.signature {
        last.signature = Some(view.signature_text.clone());
    }
    pushed
}

/// Draws the controller's view. Only the fields the controller changed are set (see [`changes`]).
fn push<W: MailWindow>(ui: &W, controller: &MailController, last: &Mutex<Last>) {
    let view = controller.view();
    let pushed = changes(&mut lock(last), &view);
    // The lock is released before the window draws: drawing can run the window's callbacks, which reach the controller.
    ui.show_view(&view, pushed);
}

impl<W: MailWindow> MailSession for MailPage<W> {
    fn download_attachment(&self, message_id: &str, id: &str, done: AttachmentDone) -> bool {
        let Some(controller) = self.controller() else {
            return false;
        };
        let epoch = self.epoch.clone();
        let started = epoch.load(Ordering::SeqCst);
        controller.attachment_opened(
            message_id,
            id,
            Box::new(move |result| {
                // Dropped when the session changed, so it never shows another person's file.
                if epoch.load(Ordering::SeqCst) == started {
                    done(result.map_err(|e| e.message));
                }
            }),
        );
        true
    }

    fn started(&self) {
        self.ended();
        let Some(source) = self.data.borrow().clone() else {
            return;
        };
        let mine = self.epoch.load(Ordering::SeqCst);
        let (api, token) = (source.api(), source.token());
        let slot: Arc<Mutex<Option<MailController>>> = Arc::new(Mutex::new(None));
        let last: Arc<Mutex<Last>> = Arc::new(Mutex::new(Last::default()));
        let window = Arc::new(Mutex::new(self.ui.clone()));

        let transport = Arc::new(SpaceTransport::<W> {
            source,
            ui: window.clone(),
        });

        let on_change: Arc<dyn Fn() + Send + Sync> = {
            let (slot, last, epoch, window) = (
                slot.clone(),
                last.clone(),
                self.epoch.clone(),
                window.clone(),
            );
            Arc::new(move || {
                let (slot, last, epoch) = (slot.clone(), last.clone(), epoch.clone());
                let weak = lock(&window).clone();
                ui_thread(&weak, move |ui: &W| {
                    if epoch.load(Ordering::SeqCst) != mine {
                        return;
                    }
                    let controller = lock(&slot).clone();
                    if let Some(controller) = controller {
                        push(ui, &controller, &last);
                    }
                });
            })
        };
        // A new message shows an OS notification. Its click opens the thread, but only while this session is still the
        // signed-in one. A failure is logged once per session, with no mail content.
        let failed_once = Arc::new(AtomicBool::new(false));
        let on_notify: Arc<dyn Fn(MailNotification) + Send + Sync> = {
            let (window, slot, epoch) = (window.clone(), slot.clone(), self.epoch.clone());
            Arc::new(move |note: MailNotification| {
                let subject = note.subject.trim();
                let notice = OsNotification {
                    // One toast per thread: a newer message in the same thread replaces the one still shown.
                    id: note.thread_id.clone(),
                    title: note.sender.clone(),
                    body: if subject.is_empty() {
                        "(No subject)".to_owned()
                    } else {
                        subject.to_owned()
                    },
                };
                let (inbox, thread) = (note.inbox_id.clone(), note.thread_id.clone());
                let (window, slot, epoch) = (window.clone(), slot.clone(), epoch.clone());
                let on_click: Box<dyn FnOnce() + Send + 'static> = Box::new(move || {
                    let _ = slint::invoke_from_event_loop(move || {
                        if epoch.load(Ordering::SeqCst) != mine {
                            return;
                        }
                        let weak = lock(&window).clone();
                        if let Some(ui) = weak.upgrade() {
                            ui.focus_window();
                            ui.navigate_to_mail();
                        }
                        let controller = lock(&slot).clone();
                        if let Some(controller) = controller {
                            controller.open_thread(&inbox, &thread);
                        }
                    });
                });
                if let Err(reason) = show_notification(NOTIFICATION_APP_ID, &notice, on_click)
                    && !failed_once.swap(true, Ordering::SeqCst)
                {
                    eprintln!("mail: a notification could not be shown: {reason}");
                }
            })
        };
        // A random v4 UUID per draft: a clash would overwrite a saved draft.
        let new_id: Arc<dyn Fn() -> String + Send + Sync> =
            Arc::new(|| uuid::Uuid::new_v4().to_string());
        let now: Arc<dyn Fn() -> f64 + Send + Sync> = Arc::new(now_ms);

        let format_time: Arc<dyn Fn(f64) -> String + Send + Sync> = Arc::new(format_local);

        let controller = MailController::new(
            transport,
            false,
            on_change,
            on_notify,
            new_id,
            now,
            format_time,
        );
        *lock(&slot) = Some(controller.clone());

        // The live socket starts with the session. Each event is checked against this session guard on the socket
        // thread and again on the UI thread, before it reaches the controller.
        let guard = MailGuard::new(self.epoch.clone());
        let socket_sink: MailSink = {
            let (guard, slot, window) = (guard.clone(), slot.clone(), window.clone());
            Arc::new(move |stamp: Stamp, event: MailLiveEvent| {
                if !guard.accepts(stamp) {
                    return;
                }
                let weak = lock(&window).clone();
                let (guard, slot) = (guard.clone(), slot.clone());
                ui_thread(&weak, move |_ui: &W| {
                    if !guard.accepts(stamp) {
                        return;
                    }
                    let controller = lock(&slot).clone();
                    let Some(controller) = controller else { return };
                    match event {
                        MailLiveEvent::Text(json) => controller.on_event(&json),
                        MailLiveEvent::Connected { reconnect: true } => controller.on_reconnected(),
                        MailLiveEvent::Disconnected => controller.refresh(),
                        MailLiveEvent::Connected { reconnect: false }
                        | MailLiveEvent::Ended { .. } => {}
                    }
                });
            })
        };
        let socket = token.map(|token| MailLive::connect(api, token, mine, guard, socket_sink));
        let connected = socket
            .as_ref()
            .map(MailLive::connected_flag)
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));

        // While the socket is down, the list reloads every minute. Dropping the timer (at sign-out) stops it.
        let refresh = Timer::default();
        let for_timer = controller.clone();
        refresh.start(TimerMode::Repeated, REFRESH, move || {
            if !connected.load(Ordering::SeqCst) {
                for_timer.refresh();
            }
        });

        *self.live.borrow_mut() = Some(Live {
            controller: controller.clone(),
            slot,
            _refresh: refresh,
            _socket: socket,
        });
        controller.opened();
        if self.pending_compose.replace(false) {
            controller.compose_new();
        }
    }

    fn ended(&self) {
        // Results from the old session are ignored from now on, even ones already on the way.
        self.epoch.fetch_add(1, Ordering::SeqCst);
        let live = self.live.borrow_mut().take();
        if let Some(live) = live {
            // reset() clears the controller's state and makes its replies in flight stale. Then it is dropped.
            live.controller.reset();
            *lock(&live.slot) = None;
        }
        self.pending_compose.set(false);
        if let Some(ui) = self.ui.upgrade() {
            ui.show_view(
                &MailView {
                    state: "loading".to_owned(),
                    ..MailView::default()
                },
                Pushed {
                    compose: true,
                    search: true,
                    create: true,
                    signature: true,
                    event: true,
                    contacts_search: true,
                    promote: true,
                },
            );
        }
    }

    fn compose_new_requested(&self) {
        match self.controller() {
            Some(controller) => controller.compose_new(),
            None => self.pending_compose.set(true),
        }
    }
}

/// The transport: the controller's requests through the session's [`DataSource`]. Results come back on the UI thread.
struct SpaceTransport<W: MailWindow> {
    source: Arc<DataSource>,
    /// The window's weak handle, behind a mutex so the transport is `Sync`.
    ui: Arc<Mutex<Weak<W>>>,
}

impl<W: MailWindow> SpaceTransport<W> {
    fn run<T, F, Fut>(&self, work: F, done: Box<dyn FnOnce(Result<T, MailError>) + Send>)
    where
        T: Send + 'static,
        F: FnOnce(Arc<ApiClient>, String) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, MailCallError>>,
    {
        // `fetch` takes work that ends in a `ClientError` (the missing session). The mail result travels inside its `Ok`.
        let weak = lock(&self.ui).clone();
        self.source.fetch(
            &weak,
            move |api, token| async move { Ok::<_, ClientError>(work(api, token).await) },
            move |_ui: &W, result: Result<Result<T, MailCallError>, ClientError>| match result {
                Ok(inner) => done(inner.map_err(to_mail_error)),
                Err(error) => done(Err(to_mail_error(MailCallError::Client(error)))),
            },
        );
    }
}

impl<W: MailWindow> MailTransport for SpaceTransport<W> {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        done: Box<dyn FnOnce(Result<Value, MailError>) + Send>,
    ) {
        let Some(method) = method_of(method) else {
            done(Err(MailError::new(
                None,
                None,
                "This request is not supported.",
            )));
            return;
        };
        let path = path.to_string();
        let body = body.map(|value| value.to_string());
        self.run(
            move |api, token| async move { api.mail_json(&token, method, &path, body).await },
            done,
        );
    }

    fn upload(
        &self,
        path: &str,
        filename: &str,
        mime: &str,
        bytes: Vec<u8>,
        done: Box<dyn FnOnce(Result<Value, MailError>) + Send>,
    ) {
        let (path, filename, mime) = (path.to_string(), filename.to_string(), mime.to_string());
        self.run(
            move |api, token| async move {
                api.mail_upload(&token, &path, &filename, &mime, bytes)
                    .await
            },
            done,
        );
    }

    fn download(&self, path: &str, done: Box<dyn FnOnce(Result<Vec<u8>, MailError>) + Send>) {
        let path = path.to_string();
        self.run(
            move |api, token| async move { api.mail_download(&token, &path).await },
            done,
        );
    }
}

/// The controller's method name as the HTTP method.
fn method_of(name: &str) -> Option<Method> {
    match name {
        "GET" => Some(Method::Get),
        "POST" => Some(Method::Post),
        "PATCH" => Some(Method::Patch),
        "PUT" => Some(Method::Put),
        "DELETE" => Some(Method::Delete),
        _ => None,
    }
}

/// A failed mail call as the controller's error. The server's `error` code is kept in `code`, and its whole JSON body in
/// `details`. A 401 is the session ending.
pub fn to_mail_error(error: MailCallError) -> MailError {
    match error {
        MailCallError::Server {
            status,
            error,
            message,
            details,
        } => MailError::new(Some(status), Some(error.as_str()), message).with_details(details),
        MailCallError::Client(ClientError::Unauthorized) => MailError::new(
            Some(401),
            Some("unauthorized"),
            error_text(&ClientError::Unauthorized),
        ),
        MailCallError::Client(other) => MailError::new(None, None, error_text(&other)),
    }
}

/// A `#RRGGBB` label colour as its channels (the `#` is optional). Anything else is `None`.
pub fn hex_rgb(text: &str) -> Option<(u8, u8, u8)> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    Some(((value >> 16) as u8, (value >> 8) as u8, value as u8))
}

/// Parses a local date-time `YYYY-MM-DD HH:MM` into epoch milliseconds. `None` for anything else, or a time that does not
/// exist.
pub fn parse_local(text: &str) -> Option<f64> {
    let (date, time) = text.trim().split_once(' ')?;
    let mut parts = date.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let (hour, minute) = time.split_once(':')?;
    let hour: u32 = hour.parse().ok()?;
    let minute: u32 = minute.parse().ok()?;
    if !valid_date(year, month, day) || hour > 23 || minute > 59 {
        return None;
    }
    local_ms(year, month, day, hour, minute)
}

/// A preset send time: 0 is tomorrow at 09:00, 1 is next Monday at 09:00 (local time).
pub fn preset_ms(preset: i32) -> Option<f64> {
    let (year, month, day, weekday) = local_today();
    let (year, month, day) = match preset {
        0 => add_days(year, month, day, 1),
        // `weekday` counts Monday as 0, so 7 - weekday is the days to the next Monday (1 to 7).
        1 => add_days(year, month, day, 7 - weekday),
        _ => return None,
    };
    local_ms(year, month, day, 9, 0)
}

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    (1..=12).contains(&month) && day >= 1 && day <= days_in_month(year, month)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn add_days(mut year: i32, mut month: u32, mut day: u32, days: u32) -> (i32, u32, u32) {
    for _ in 0..days {
        day += 1;
        if day > days_in_month(year, month) {
            day = 1;
            month += 1;
            if month > 12 {
                month = 1;
                year += 1;
            }
        }
    }
    (year, month, day)
}

/// A UTC instant (epoch milliseconds) as local date and time, `YYYY-MM-DD HH:MM`, for the invite cards.
#[cfg(not(target_arch = "wasm32"))]
fn format_local(ms: f64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms as i64).single() {
        Some(time) => time.format("%Y-%m-%d %H:%M").to_string(),
        None => String::new(),
    }
}

/// A UTC instant (epoch milliseconds) as local date and time, `YYYY-MM-DD HH:MM`, for the invite cards.
#[cfg(target_arch = "wasm32")]
fn format_local(ms: f64) -> String {
    let date = js_sys::Date::new_0();
    date.set_time(ms);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes()
    )
}

#[cfg(not(target_arch = "wasm32"))]
fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as f64)
        .unwrap_or(0.0)
}

#[cfg(target_arch = "wasm32")]
fn now_ms() -> f64 {
    js_sys::Date::now()
}

/// Today's local date as (year, month, day, weekday), with Monday as 0.
#[cfg(not(target_arch = "wasm32"))]
fn local_today() -> (i32, u32, u32, u32) {
    use chrono::{Datelike, Local};
    let now = Local::now();
    (
        now.year(),
        now.month(),
        now.day(),
        now.weekday().num_days_from_monday(),
    )
}

#[cfg(target_arch = "wasm32")]
fn local_today() -> (i32, u32, u32, u32) {
    let now = js_sys::Date::new_0();
    (
        now.get_full_year() as i32,
        now.get_month() + 1,
        now.get_date(),
        (now.get_day() + 6) % 7,
    )
}

/// Epoch milliseconds of a local date and time.
#[cfg(not(target_arch = "wasm32"))]
fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<f64> {
    use chrono::{Local, NaiveDate, TimeZone};
    let naive = NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, 0)?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|time| time.timestamp_millis() as f64)
}

#[cfg(target_arch = "wasm32")]
fn local_ms(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> Option<f64> {
    let date = js_sys::Date::new_with_year_month_day_hr_min(
        year as u32,
        month as i32 - 1,
        day as i32,
        hour as i32,
        minute as i32,
    );
    let time = date.get_time();
    (!time.is_nan()).then_some(time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_years_and_month_lengths() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2026, 4), 30);
        assert_eq!(days_in_month(2026, 12), 31);
    }

    #[test]
    fn dates_roll_over_month_and_year_ends() {
        assert_eq!(add_days(2026, 12, 31, 1), (2027, 1, 1));
        assert_eq!(add_days(2026, 2, 27, 2), (2026, 3, 1));
        assert_eq!(add_days(2024, 2, 28, 1), (2024, 2, 29));
    }

    #[test]
    fn bad_schedule_text_is_refused() {
        assert_eq!(parse_local("2026-02-30 09:00"), None);
        assert_eq!(parse_local("2026-13-01 09:00"), None);
        assert_eq!(parse_local("2026-01-01 24:00"), None);
        assert_eq!(parse_local("tomorrow"), None);
        assert_eq!(parse_local("2026-01-01"), None);
        assert_eq!(parse_local("2026-01-01 09:00:00"), None);
        assert!(parse_local("2026-06-01 09:30").is_some());
    }

    #[test]
    fn a_refresh_pushes_only_what_the_controller_changed() {
        let mut view = MailView {
            search: "invoice".to_string(),
            ..MailView::default()
        };
        let mut last = Last::default();
        // The first draw sets every field.
        assert_eq!(
            changes(&mut last, &view),
            Pushed {
                compose: true,
                search: true,
                create: true,
                signature: true,
                event: true,
                contacts_search: true,
                promote: true,
            }
        );
        // A refresh with nothing new pushes nothing, so text the user is typing stays as it is.
        assert_eq!(changes(&mut last, &view), Pushed::default());
        // The controller changes the draft: only the draft is pushed.
        view.compose.body = "from the controller".to_string();
        assert_eq!(
            changes(&mut last, &view),
            Pushed {
                compose: true,
                ..Pushed::default()
            }
        );
    }

    #[test]
    fn label_colours_parse_as_hex() {
        assert_eq!(hex_rgb("#1a2B3c"), Some((0x1a, 0x2b, 0x3c)));
        assert_eq!(hex_rgb("1a2b3c"), Some((0x1a, 0x2b, 0x3c)));
        assert_eq!(hex_rgb("red"), None);
        assert_eq!(hex_rgb("#12345"), None);
    }

    #[test]
    fn methods_map_to_the_http_method() {
        assert_eq!(method_of("PATCH"), Some(Method::Patch));
        assert_eq!(method_of("TRACE"), None);
    }

    #[test]
    fn server_error_codes_reach_the_controller() {
        let body = serde_json::json!({"error": "sending_unavailable", "message": "Sending is unavailable."});
        let error = to_mail_error(MailCallError::Server {
            status: 503,
            error: "sending_unavailable".to_string(),
            message: "Sending is unavailable.".to_string(),
            details: body.clone(),
        });
        assert_eq!(error.status, Some(503));
        assert_eq!(error.code.as_deref(), Some("sending_unavailable"));
        assert_eq!(error.message, "Sending is unavailable.");
        assert_eq!(error.details, Some(Box::new(body)));
        let unauthorized = to_mail_error(MailCallError::Client(ClientError::Unauthorized));
        assert_eq!(unauthorized.status, Some(401));
    }
}
