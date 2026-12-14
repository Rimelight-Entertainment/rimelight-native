//! Glue between the shared Mail page (`mail_ui`) and the window's `MailState` global.
//!
//! The controller answers on worker threads (ehttp) and reports each change through `on_change`. That posts a snapshot of
//! its view to the event loop, and only the event loop writes to the window. Text the user types (search, compose, create
//! and signature) belongs to the window until the controller changes it: a field is written only when the controller
//! changed it since the last snapshot, so typing is never overwritten.
//!
//! Attachments: the file picker and the save dialog run on their own thread on desktop (the reads and writes too), so the
//! UI thread never waits on them. On the web they use the browser's file input and a download link. A download is never
//! opened, and a save never replaces an existing file. Failures show as a notice.
//!
//! Live updates: one socket to `{api_base}/mail/events` on desktop, started with the app (see [`Inbox::new`]). It waits
//! while signed out, and reconnects with capped, jittered backoff. The web has no socket yet, so it refreshes every minute
//! (the same as desktop while the socket is down). See the stage 2 notes in the report.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use mail_ui::{
    MAX_ATTACHMENT_BYTES, MailController, MailError, MailNotification, MailTransport, MailView,
};
use rimelight_personal_core::{ApiClient, ApiError, BearerSource};
use serde_json::Value;
use slint::{Color, ComponentHandle as _, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::AppWindow;
use crate::generated::{
    MailAttachmentRow, MailComposeData, MailContactRow, MailFolderRow, MailInboxRow,
    MailInviteData, MailLabelRow, MailMessageRow, MailState, MailThreadRow, SelectItem,
};

// The view the window last showed. Only the event loop reads and writes it.
thread_local! {
    static SHOWN: RefCell<MailView> = RefCell::new(MailView::default());
}

/// Opens a route in the shell.
type Navigator = Box<dyn Fn(&str)>;

// The shell's route opener, set by [`set_navigator`]. The shell holds the reference weakly, so this is not a cycle.
thread_local! {
    static NAVIGATE: RefCell<Option<Navigator>> = const { RefCell::new(None) };
    /// The controller and session counter of the app's mail page, for the sign-out hook.
    static MAIL: RefCell<Option<MailHooks>> = const { RefCell::new(None) };
}

/// What the sign-out hook reaches: the controller, the session counter and the attachment preview.
struct MailHooks {
    controller: MailController,
    session: Arc<AtomicU64>,
    preview: Rc<mail_preview::Preview>,
}

/// Closes the attachment preview (removing its temporary file). Call it on exit, from the UI thread.
pub fn close_preview() {
    MAIL.with(|m| {
        if let Some(hooks) = m.borrow().as_ref() {
            hooks.preview.close();
        }
    });
}

/// Sets the function that opens a route in the shell (a notification click opens `/mail`). Call it on the UI thread once
/// the shell exists.
pub fn set_navigator(open: impl Fn(&str) + 'static) {
    NAVIGATE.with(|n| *n.borrow_mut() = Some(Box::new(open)));
}

/// Clears the mail page and ends its live session. Call it from the sign-out path, on the UI thread. Without the mail page
/// it does nothing.
pub fn sign_out() {
    MAIL.with(|m| {
        if let Some(hooks) = m.borrow().as_ref() {
            hooks.session.fetch_add(1, Ordering::Relaxed);
            hooks.preview.close();
            hooks.controller.reset();
        }
    });
}

/// How often the page refreshes while the live socket is down (and on the web, which has no socket yet).
const REFRESH_EVERY: Duration = Duration::from_secs(60);

/// The shell's handle on the mail page: the controller that the quick actions and the window callbacks drive, and the
/// live socket and refresh timer that keep it current. Dropping it stops both.
pub struct Inbox {
    controller: MailController,
    _link: Link,
    _refresh: Timer,
    /// The attachment preview. Closed on sign-out and on exit, so its temporary file is removed.
    _preview: Rc<mail_preview::Preview>,
}

use crate::pages::mail_preview;

impl Inbox {
    /// Connects the window's mail page to a controller that talks to the personal API through `api`. The live socket
    /// (desktop) and the refresh timer start here, at app start, not when the Inbox page first opens. `bearer` is the
    /// session the socket authenticates with, and `api_base` the API root (the same one `api` uses).
    pub fn new(
        ui: &AppWindow,
        api: Arc<ApiClient>,
        bearer: Arc<dyn BearerSource>,
        api_base: String,
    ) -> Self {
        // The controller needs the callbacks before it exists, so the change callback reads it from this slot.
        let slot: Arc<OnceLock<MailController>> = Arc::new(OnceLock::new());
        let weak = ui.as_weak();
        let posted = slot.clone();
        let on_change: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let weak = weak.clone();
            let slot = posted.clone();
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if let Some(controller) = slot.get() {
                    show_view(&ui, &controller.view());
                }
            });
        });

        let transport: Arc<dyn MailTransport> = Arc::new(ApiTransport {
            api: api.as_ref().clone(),
        });
        // The session number: sign-out bumps it, so a notification clicked from an old session does nothing.
        let session = Arc::new(AtomicU64::new(0));
        let on_notify = os_notifier(ui.as_weak(), slot.clone(), session.clone());
        let controller = MailController::new(
            transport,
            true,
            on_change,
            on_notify,
            Arc::new(|| uuid::Uuid::new_v4().to_string()),
            Arc::new(|| chrono::Utc::now().timestamp_millis() as f64),
            Arc::new(format_local_time),
        );
        let _ = slot.set(controller.clone());
        wire(ui, &controller);

        let save_weak = ui.as_weak();
        let save: Rc<dyn Fn(String, Vec<u8>)> = Rc::new(move |name, bytes| {
            download_file(save_weak.clone(), name, bytes);
        });
        let preview = Rc::new(mail_preview::wire(ui, controller.clone(), save));
        MAIL.with(|m| {
            *m.borrow_mut() = Some(MailHooks {
                controller: controller.clone(),
                session: session.clone(),
                preview: preview.clone(),
            })
        });
        let link = Link::start(controller.clone(), bearer, api_base, session);
        let refresh = Timer::default();
        let (refresh_controller, connected) = (controller.clone(), link.connected.clone());
        refresh.start(TimerMode::Repeated, REFRESH_EVERY, move || {
            if !connected.load(Ordering::Relaxed) {
                refresh_controller.refresh();
            }
        });
        Self {
            controller,
            _link: link,
            _refresh: refresh,
            _preview: preview,
        }
    }

    /// The New Email quick action: a blank compose from the selected inbox. Works before the mail has loaded.
    pub fn compose_new(&self) {
        self.controller.compose_new();
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Live socket (desktop). The web has none yet, so its `connected` stays false and the page refreshes on the timer.
// ---------------------------------------------------------------------------------------------------------------------

/// The app id of the Windows shortcut, which Windows shows notifications under.
const NOTIFY_APP_ID: &str = "velopack.RimelightPersonal";

/// The notifier the controller calls for each new message. The toast is keyed by thread, so a newer message replaces an
/// older toast of the same thread. A click shows the window and opens the thread, but only while the session that
/// notified is still the current one. A refused notification is logged once, without any of its text.
fn os_notifier(
    weak: slint::Weak<AppWindow>,
    slot: Arc<OnceLock<MailController>>,
    session: Arc<AtomicU64>,
) -> Arc<dyn Fn(MailNotification) + Send + Sync> {
    let logged = Arc::new(AtomicBool::new(false));
    Arc::new(move |note: MailNotification| {
        let generation = session.load(Ordering::Relaxed);
        let body = if note.subject.trim().is_empty() {
            "(No subject)".to_owned()
        } else {
            note.subject.clone()
        };
        let notification = rimelight_platform::OsNotification {
            id: format!("mail-{}", note.thread_id),
            title: note.sender.clone(),
            body,
        };
        let (weak, slot, session) = (weak.clone(), slot.clone(), session.clone());
        let (inbox_id, thread_id) = (note.inbox_id.clone(), note.thread_id.clone());
        let on_click = Box::new(move || {
            let _ = weak.upgrade_in_event_loop(move |ui| {
                if session.load(Ordering::Relaxed) != generation {
                    return;
                }
                let window = ui.window();
                let _ = window.show();
                window.set_minimized(false);
                #[cfg(windows)]
                rimelight_platform::focus_window(window);
                NAVIGATE.with(|n| {
                    if let Some(open) = n.borrow().as_ref() {
                        open("/mail");
                    }
                });
                if let Some(controller) = slot.get() {
                    controller.open_thread(&inbox_id, &thread_id);
                }
            });
        });
        if rimelight_platform::show_notification(NOTIFY_APP_ID, &notification, on_click).is_err()
            && !logged.swap(true, Ordering::Relaxed)
        {
            rimelight_platform::log_line("mail: an OS notification could not be shown");
        }
    })
}

/// The live link: a flag the socket thread reads, `connected` (read by the refresh timer), and the stop flag that drop
/// sets. There is one link per app, made by [`Inbox::new`].
struct Link {
    connected: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    stop: Arc<AtomicBool>,
    #[cfg(target_arch = "wasm32")]
    _check: slint::Timer,
}

impl Link {
    fn start(
        controller: MailController,
        bearer: Arc<dyn BearerSource>,
        api_base: String,
        session: Arc<AtomicU64>,
    ) -> Self {
        let connected = Arc::new(AtomicBool::new(false));
        #[cfg(not(target_arch = "wasm32"))]
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (stop_flag, connected_flag) = (stop.clone(), connected.clone());
            let spawned = std::thread::Builder::new()
                .name("mail-live".into())
                .spawn(move || {
                    live::run(
                        controller,
                        bearer,
                        api_base,
                        stop_flag,
                        connected_flag,
                        session,
                    );
                });
            if spawned.is_err() {
                // Without the thread the refresh timer carries the page.
                connected.store(false, Ordering::Relaxed);
            }
        }
        #[cfg(target_arch = "wasm32")]
        let check = {
            let live = web::Live::new(controller, bearer, api_base, connected.clone(), session);
            let timer = slint::Timer::default();
            timer.start(TimerMode::Repeated, web::CHECK_EVERY, move || live.tick());
            timer
        };
        Self {
            connected,
            #[cfg(not(target_arch = "wasm32"))]
            stop,
            #[cfg(target_arch = "wasm32")]
            _check: check,
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The socket's backoff, shared by both targets: 1 s doubled per failed attempt, at most 30 s, then 80% to 120% of that
/// (never above the cap). `jitter` is in [0, 1).
fn backoff(attempt: u32, jitter: f64) -> Duration {
    const MAX_MS: u64 = 30_000;
    let base = 1_000u64.saturating_mul(1u64 << attempt.min(5)).min(MAX_MS);
    let percent = 80.0 + 40.0 * jitter.clamp(0.0, 0.999);
    let delay = ((base as f64) * percent / 100.0) as u64;
    Duration::from_millis(delay.min(MAX_MS))
}

/// `{api_base}/mail/events` with the scheme changed to ws or wss. `None` for a base that is not http(s).
fn events_url(api_base: &str) -> Option<String> {
    let base = api_base.trim_end_matches('/');
    if let Some(rest) = base.strip_prefix("https://") {
        Some(format!("wss://{rest}/mail/events"))
    } else {
        base.strip_prefix("http://")
            .map(|rest| format!("ws://{rest}/mail/events"))
    }
}

/// The browser socket. The browser sends the sign-in cookie with the handshake, because a WebSocket cannot set headers.
/// Callbacks hold a weak reference, and a generation number per connection drops frames from an older one.
#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;

    use js_sys::Date;
    use mail_ui::MailController;
    use rimelight_personal_core::BearerSource;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use web_sys::{MessageEvent, WebSocket};

    /// How often the page checks the session and the socket (on the UI thread).
    pub const CHECK_EVERY: Duration = Duration::from_millis(500);

    pub struct Live {
        controller: MailController,
        bearer: Arc<dyn BearerSource>,
        api_base: String,
        connected: Arc<AtomicBool>,
        /// The session number the notifier checks. Bumped on sign-out.
        session: Arc<AtomicU64>,
        /// The generation of the newest connection. Bumped by each connect and by sign-out.
        generation: AtomicU64,
        socket: RefCell<Option<Socket>>,
        /// True once the open socket has closed; the next check drops it (never inside its own callback).
        closed: Cell<bool>,
        attempt: Cell<u32>,
        joined_before: Cell<bool>,
        signed_in: Cell<bool>,
        /// Epoch ms before which no connect is tried. Infinity when the base URL cannot be used.
        retry_at: Cell<f64>,
    }

    struct Socket {
        ws: WebSocket,
        _open: Closure<dyn FnMut()>,
        _message: Closure<dyn FnMut(MessageEvent)>,
        _close: Closure<dyn FnMut()>,
        _error: Closure<dyn FnMut()>,
    }

    impl Drop for Socket {
        fn drop(&mut self) {
            self.ws.set_onopen(None);
            self.ws.set_onmessage(None);
            self.ws.set_onclose(None);
            self.ws.set_onerror(None);
            let _ = self.ws.close();
        }
    }

    impl Live {
        pub fn new(
            controller: MailController,
            bearer: Arc<dyn BearerSource>,
            api_base: String,
            connected: Arc<AtomicBool>,
            session: Arc<AtomicU64>,
        ) -> Rc<Self> {
            Rc::new(Self {
                controller,
                bearer,
                api_base,
                connected,
                session,
                generation: AtomicU64::new(0),
                socket: RefCell::new(None),
                closed: Cell::new(false),
                attempt: Cell::new(0),
                joined_before: Cell::new(false),
                signed_in: Cell::new(false),
                retry_at: Cell::new(0.0),
            })
        }

        /// Runs every check tick on the UI thread: sign-out, closed sockets, and reconnects when they are due.
        pub fn tick(self: &Rc<Self>) {
            if self.bearer.credential().is_none() {
                if self.signed_in.replace(false) {
                    // Signed out: drop the socket, ignore frames still in flight, and clear the page.
                    self.generation.fetch_add(1, Ordering::Relaxed);
                    self.session.fetch_add(1, Ordering::Relaxed);
                    self.socket.borrow_mut().take();
                    self.closed.set(false);
                    self.joined_before.set(false);
                    self.attempt.set(0);
                    self.retry_at.set(0.0);
                    self.connected.store(false, Ordering::Relaxed);
                    self.controller.reset();
                }
                return;
            }
            self.signed_in.set(true);
            if self.closed.replace(false) {
                self.socket.borrow_mut().take();
            }
            if self.socket.borrow().is_some() || Date::now() < self.retry_at.get() {
                return;
            }
            self.connect();
        }

        fn connect(self: &Rc<Self>) {
            let Some(url) = super::events_url(&self.api_base) else {
                self.retry_at.set(f64::INFINITY);
                return;
            };
            let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
            let Ok(ws) = WebSocket::new(&url) else {
                self.schedule_retry();
                return;
            };
            let (w1, w2, w3, w4) = (
                Rc::downgrade(self),
                Rc::downgrade(self),
                Rc::downgrade(self),
                Rc::downgrade(self),
            );
            let open = Closure::wrap(Box::new(move || {
                if let Some(live) = w1.upgrade() {
                    live.on_open(generation);
                }
            }) as Box<dyn FnMut()>);
            let message = Closure::wrap(Box::new(move |event: MessageEvent| {
                if let Some(live) = w2.upgrade() {
                    live.on_message(generation, &event);
                }
            }) as Box<dyn FnMut(MessageEvent)>);
            let close = Closure::wrap(Box::new(move || {
                if let Some(live) = w3.upgrade() {
                    live.on_close(generation);
                }
            }) as Box<dyn FnMut()>);
            let error = Closure::wrap(Box::new(move || {
                if let Some(live) = w4.upgrade() {
                    live.on_close(generation);
                }
            }) as Box<dyn FnMut()>);
            ws.set_onopen(Some(open.as_ref().unchecked_ref()));
            ws.set_onmessage(Some(message.as_ref().unchecked_ref()));
            ws.set_onclose(Some(close.as_ref().unchecked_ref()));
            ws.set_onerror(Some(error.as_ref().unchecked_ref()));
            *self.socket.borrow_mut() = Some(Socket {
                ws,
                _open: open,
                _message: message,
                _close: close,
                _error: error,
            });
        }

        fn is_current(&self, generation: u64) -> bool {
            self.generation.load(Ordering::Relaxed) == generation
        }

        fn on_open(&self, generation: u64) {
            if !self.is_current(generation) {
                return;
            }
            self.attempt.set(0);
            self.connected.store(true, Ordering::Relaxed);
            if self.joined_before.replace(true) {
                // Events missed while the socket was down are recovered by reloading the list.
                self.controller.on_reconnected();
            }
        }

        fn on_message(&self, generation: u64, event: &MessageEvent) {
            if !self.is_current(generation) {
                return;
            }
            if let Some(text) = event.data().as_string() {
                self.controller.on_event(&text);
            }
        }

        fn on_close(&self, generation: u64) {
            if !self.is_current(generation) || self.closed.replace(true) {
                return;
            }
            self.connected.store(false, Ordering::Relaxed);
            self.schedule_retry();
        }

        fn schedule_retry(&self) {
            let delay = super::backoff(self.attempt.get(), js_sys::Math::random());
            self.attempt.set(self.attempt.get().saturating_add(1));
            self.retry_at.set(Date::now() + delay.as_millis() as f64);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod live {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use futures_util::StreamExt;
    use mail_ui::MailController;
    use rimelight_personal_core::{ACCESS_HEADER, BearerSource};
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue;

    /// How often a signed-out socket checks again.
    const SIGNED_OUT_WAIT: Duration = Duration::from_secs(5);
    /// How often a connected socket checks the session.
    const CHECK_EVERY: Duration = Duration::from_millis(500);
    /// How long a connection attempt may take before it is given up.
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
    /// How often a wait or a read checks the stop flag. A stop is seen within this time.
    const STOP_POLL: Duration = Duration::from_millis(100);

    /// Runs the socket until `stop` is set. Called on its own thread. Only one runs, because [`super::Link::start`] is
    /// called once per app.
    pub fn run(
        controller: MailController,
        bearer: Arc<dyn BearerSource>,
        api_base: String,
        stop: Arc<AtomicBool>,
        connected: Arc<AtomicBool>,
        session: Arc<AtomicU64>,
    ) {
        install_crypto_provider();
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(pump(controller, bearer, api_base, stop, connected, session));
    }

    async fn pump(
        controller: MailController,
        bearer: Arc<dyn BearerSource>,
        api_base: String,
        stop: Arc<AtomicBool>,
        connected: Arc<AtomicBool>,
        session: Arc<AtomicU64>,
    ) {
        let Some(url) = super::events_url(&api_base) else {
            return;
        };
        let mut attempt: u32 = 0;
        let mut joined_before = false;
        let mut signed_in = false;
        // Each connection gets a number. A frame is handed to the page only while its connection is still the current one.
        let mut generation: u64 = 0;
        while !stop.load(Ordering::Relaxed) {
            // Signed out: no token, so no socket. The first time that happens the page is cleared.
            let Some(token) = bearer.credential() else {
                if signed_in {
                    signed_in = false;
                    joined_before = false;
                    generation += 1;
                    session.fetch_add(1, Ordering::Relaxed);
                    controller.reset();
                }
                wait(&stop, SIGNED_OUT_WAIT).await;
                continue;
            };
            signed_in = true;
            let Ok(mut request) = url.as_str().into_client_request() else {
                return;
            };
            let Ok(value) = HeaderValue::from_str(&token.value) else {
                wait(&stop, SIGNED_OUT_WAIT).await;
                continue;
            };
            request.headers_mut().insert(ACCESS_HEADER, value);
            // Connecting is bounded by a timeout and can be stopped at once.
            let connecting =
                tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request));
            let socket = tokio::select! {
                _ = until_stopped(&stop) => break,
                answer = connecting => match answer {
                    Ok(Ok((socket, _))) => socket,
                    _ => {
                        wait(&stop, super::backoff(attempt, jitter())).await;
                        attempt = attempt.saturating_add(1);
                        continue;
                    }
                },
            };
            attempt = 0;
            generation += 1;
            let connection = generation;
            connected.store(true, Ordering::Relaxed);
            if joined_before {
                // Events missed while the socket was down are recovered by reloading the list.
                controller.on_reconnected();
            }
            joined_before = true;

            let (_sink, mut stream) = socket.split();
            let mut check = tokio::time::interval(CHECK_EVERY);
            loop {
                tokio::select! {
                    _ = until_stopped(&stop) => break,
                    message = stream.next() => match message {
                        Some(Ok(Message::Text(text))) => {
                            if connection == generation {
                                controller.on_event(text.as_str());
                            }
                        }
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                        // Pings, pongs and binary frames need no action; the server sends events as text.
                        Some(Ok(_)) => {}
                    },
                    _ = check.tick() => {
                        // Sign-out clears the token: close the socket with it.
                        if bearer.credential().is_none() {
                            break;
                        }
                    }
                }
            }
            connected.store(false, Ordering::Relaxed);
            if stop.load(Ordering::Relaxed) {
                break;
            }
            wait(&stop, super::backoff(attempt, jitter())).await;
            attempt = attempt.saturating_add(1);
        }
        connected.store(false, Ordering::Relaxed);
    }

    /// Random-enough jitter in [0, 1) from the clock's sub-second part.
    fn jitter() -> f64 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| u64::from(d.subsec_nanos()))
            .unwrap_or(0);
        (nanos % 1_000) as f64 / 1_000.0
    }

    /// Completes once `stop` is set. Polled on each wait, so a stop is seen within the poll interval.
    async fn until_stopped(stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            tokio::time::sleep(STOP_POLL).await;
        }
    }

    /// Sleeps for `total`, waking up to check the stop flag.
    async fn wait(stop: &AtomicBool, total: Duration) {
        let end = Instant::now() + total;
        while !stop.load(Ordering::Relaxed) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            tokio::time::sleep(left.min(STOP_POLL)).await;
        }
    }

    fn install_crypto_provider() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Transport: the app's signed API client, under `/mail`
// ---------------------------------------------------------------------------------------------------------------------

/// The mail API's transport. Every request carries the session token through [`ApiClient::raw`].
struct ApiTransport {
    api: ApiClient,
}

impl MailTransport for ApiTransport {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        done: Box<dyn FnOnce(Result<Value, MailError>) + Send>,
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
            &mail_path(path),
            content_type,
            bytes,
            move |result| done(json_result(result)),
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
        // A multipart body with one part, named `file`, as the server reads it.
        let boundary = format!("rimelight{}", uuid::Uuid::new_v4().simple());
        let name = header_safe(filename);
        let mime = header_safe(mime);
        let mut body = Vec::with_capacity(bytes.len() + 256);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let content_type = format!("multipart/form-data; boundary={boundary}");
        self.api.raw(
            "POST",
            &mail_path(path),
            Some(content_type.as_str()),
            body,
            move |result| done(json_result(result)),
        );
    }

    fn download(&self, path: &str, done: Box<dyn FnOnce(Result<Vec<u8>, MailError>) + Send>) {
        self.api
            .raw("GET", &mail_path(path), None, Vec::new(), move |result| {
                let outcome = match split(result) {
                    Ok((status, bytes)) if (200..300).contains(&status) => Ok(bytes),
                    Ok((status, bytes)) => Err(error_from(status, &bytes)),
                    Err(e) => Err(e),
                };
                done(outcome);
            });
    }
}

fn mail_path(path: &str) -> String {
    format!("/mail{path}")
}

/// A filename or MIME type that is safe inside a quoted multipart header.
fn header_safe(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == '"' || c == '\\' { '_' } else { c })
        .collect()
}

/// Splits a transport answer into its status and body. A request that never completed, or a 401 without a session
/// token, has no status.
fn split(result: Result<(u16, Vec<u8>), ApiError>) -> Result<(u16, Vec<u8>), MailError> {
    match result {
        Ok(answer) => Ok(answer),
        Err(ApiError::Status { code, body }) => Err(MailError::new(Some(code), None, body)),
        Err(ApiError::Transport(_)) => {
            Err(MailError::new(None, None, "Couldn't reach the server."))
        }
        Err(ApiError::Decode(_)) => Err(MailError::new(
            None,
            None,
            "Unexpected response from the server.",
        )),
    }
}

/// A JSON answer, or the server's error. An empty success body is `null`.
fn json_result(result: Result<(u16, Vec<u8>), ApiError>) -> Result<Value, MailError> {
    let (status, bytes) = split(result)?;
    if !(200..300).contains(&status) {
        return Err(error_from(status, &bytes));
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| MailError::new(Some(status), None, "Unexpected response from the server."))
}

/// The server's error: the `error` field of its JSON body is the machine-readable code. The message is the code in words.
fn error_from(status: u16, bytes: &[u8]) -> MailError {
    let parsed = serde_json::from_slice::<Value>(bytes).ok();
    let code = parsed.as_ref().and_then(|value| {
        value
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let message = match &code {
        Some(code) => code.replace('_', " "),
        None => format!("The server answered HTTP {status}."),
    };
    let error = MailError {
        status: Some(status),
        code,
        message,
        details: None,
    };
    match parsed {
        Some(value) => error.with_details(value),
        None => error,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Files: pick, read, save and download. Nothing here runs on the UI thread on desktop.
// ---------------------------------------------------------------------------------------------------------------------

/// Shows a notice on the window, from any thread.
fn set_notice(weak: &slint::Weak<AppWindow>, message: String) {
    let _ =
        weak.upgrade_in_event_loop(move |ui| ui.global::<MailState>().set_notice(message.into()));
}

/// A name that is safe to save under: the last path part only, no control characters or reserved punctuation, no leading
/// or trailing dots, at most 120 characters. Falls back to `attachment`.
fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    // Cut first, then trim the end again: Windows drops trailing dots and spaces, so they must not survive the cut.
    let limited: String = trimmed.chars().take(120).collect();
    let limited = limited.trim_end_matches(['.', ' ']);
    let stem = limited.split('.').next().unwrap_or("");
    let reserved = RESERVED_NAMES
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name));
    let safe = if reserved {
        format!("_{limited}")
    } else {
        limited.to_owned()
    };
    if safe.is_empty() {
        "attachment".to_owned()
    } else {
        safe
    }
}

/// Device names Windows reserves, with or without an extension (`CON.txt` is still `CON`).
const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// The MIME type for an attachment's extension, for the common types. Anything else is `application/octet-stream`.
fn mime_for(name: &str) -> &'static str {
    let extension = name.rsplit('.').next().map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("txt" | "md") => "text/plain",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("mp3") => "audio/mpeg",
        Some("mp4") => "video/mp4",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// The compose attach action: pick files, then attach each one. Desktop picks on its own thread.
#[cfg(not(target_arch = "wasm32"))]
fn pick_attachments(controller: MailController, weak: slint::Weak<AppWindow>) {
    if !FILE_DIALOGS {
        set_notice(
            &weak,
            "Attaching files needs a file picker, which this device doesn't have yet.".to_owned(),
        );
        return;
    }
    // The dialog blocks until the person answers, so it runs on its own thread.
    let spawned = std::thread::Builder::new()
        .name("mail-attach".into())
        .spawn(move || {
            for path in rimelight_platform::pick_files(&[], true) {
                attach_path(&controller, &weak, &path);
            }
        });
    let _ = spawned;
}

/// Reads one picked file (after its size check) and attaches it. Runs on the picker's thread.
#[cfg(not(target_arch = "wasm32"))]
fn attach_path(controller: &MailController, weak: &slint::Weak<AppWindow>, path: &std::path::Path) {
    let name = sanitize_filename(path.file_name().and_then(|n| n.to_str()).unwrap_or(""));
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_ATTACHMENT_BYTES => {
            set_notice(
                weak,
                format!("{name} is over 25 MB, so it wasn't attached."),
            );
            return;
        }
        Ok(_) => {}
        Err(e) => {
            set_notice(weak, format!("Couldn't read {name}: {e}"));
            return;
        }
    }
    match std::fs::read(path) {
        Ok(bytes) => controller.attach_file(&name, mime_for(&name), bytes),
        Err(e) => set_notice(weak, format!("Couldn't read {name}: {e}")),
    }
}

/// Saves a downloaded attachment through the save dialog. Runs on its own thread. A file that already exists is not
/// replaced: the notice asks for another name. The file is never opened.
#[cfg(not(target_arch = "wasm32"))]
fn save_download(weak: slint::Weak<AppWindow>, name: String, bytes: Vec<u8>) {
    let spawned = std::thread::Builder::new()
        .name("mail-save".into())
        .spawn(move || {
            let name = sanitize_filename(&name);
            if !FILE_DIALOGS {
                set_notice(
                    &weak,
                    format!(
                        "Saving {name} needs a save dialog, which this device doesn't have yet."
                    ),
                );
                return;
            }
            // Cancelled: nothing to do.
            let Some(path) = rimelight_platform::save_file_dialog(&name, &[]) else {
                return;
            };
            match write_new_file(&path, &bytes) {
                Ok(()) => set_notice(&weak, format!("Saved {name}.")),
                Err(WriteError::Exists) => set_notice(
                    &weak,
                    format!("{name} already exists there. Save it again under another name."),
                ),
                Err(WriteError::Io(e)) => set_notice(&weak, format!("Couldn't save {name}: {e}")),
            }
        });
    let _ = spawned;
}

/// Whether this build has a file picker and save dialog. Only Windows has them (rimelight_platform).
const FILE_DIALOGS: bool = cfg!(windows);

#[cfg(not(target_arch = "wasm32"))]
enum WriteError {
    Exists,
    Io(std::io::Error),
}

/// Writes `bytes` to a new file at `path`. The bytes go to a temporary file in the same folder, which is then renamed
/// into place, so a failed write never leaves a partial file under the name. An existing file is never replaced.
#[cfg(not(target_arch = "wasm32"))]
fn write_new_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), WriteError> {
    if path.exists() {
        return Err(WriteError::Exists);
    }
    let folder = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let temp = folder.join(format!(".{}.part", uuid::Uuid::new_v4().simple()));
    if let Err(e) = std::fs::write(&temp, bytes) {
        let _ = std::fs::remove_file(&temp);
        return Err(WriteError::Io(e));
    }
    // A file that appeared while the bytes were written is still not replaced.
    if path.exists() {
        let _ = std::fs::remove_file(&temp);
        return Err(WriteError::Exists);
    }
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        WriteError::Io(e)
    })
}

/// The compose attach action in the browser: the browser's file input, then one reader per file.
#[cfg(target_arch = "wasm32")]
fn pick_attachments(controller: MailController, weak: slint::Weak<AppWindow>) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Ok(element) = document.create_element("input") else {
        return;
    };
    let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>() else {
        return;
    };
    input.set_type("file");
    input.set_multiple(true);
    let picked = input.clone();
    let onchange = Closure::wrap(Box::new(move || {
        let Some(files) = picked.files() else {
            return;
        };
        for index in 0..files.length() {
            if let Some(file) = files.get(index) {
                read_browser_file(&controller, &weak, file);
            }
        }
    }) as Box<dyn FnMut()>);
    input.set_onchange(Some(onchange.as_ref().unchecked_ref()));
    // The input lives for the page; its handler is kept with it.
    onchange.forget();
    input.click();
}

/// Reads one browser `File` into the compose dialog, after its size check. The read finishes on the event loop.
#[cfg(target_arch = "wasm32")]
fn read_browser_file(
    controller: &MailController,
    weak: &slint::Weak<AppWindow>,
    file: web_sys::File,
) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let name = sanitize_filename(&file.name());
    if file.size() > MAX_ATTACHMENT_BYTES as f64 {
        set_notice(
            weak,
            format!("{name} is over 25 MB, so it wasn't attached."),
        );
        return;
    }
    let Ok(reader) = web_sys::FileReader::new() else {
        return;
    };
    let mime = match file.type_() {
        kind if !kind.is_empty() => kind,
        _ => mime_for(&name).to_owned(),
    };
    let finished = reader.clone();
    let controller = controller.clone();
    let onload = Closure::wrap(Box::new(move || {
        let Ok(result) = finished.result() else {
            return;
        };
        let bytes = js_sys::Uint8Array::new(&result).to_vec();
        controller.attach_file(&name, &mime, bytes);
    }) as Box<dyn FnMut()>);
    reader.set_onload(Some(onload.as_ref().unchecked_ref()));
    onload.forget();
    let _ = reader.read_as_array_buffer(&file);
}

/// Saves a downloaded attachment. Desktop asks where, through the save dialog. The browser downloads it to its own folder.
#[cfg(not(target_arch = "wasm32"))]
fn download_file(weak: slint::Weak<AppWindow>, name: String, bytes: Vec<u8>) {
    save_download(weak, name, bytes);
}

#[cfg(target_arch = "wasm32")]
fn download_file(weak: slint::Weak<AppWindow>, name: String, bytes: Vec<u8>) {
    use wasm_bindgen::JsCast;

    let name = sanitize_filename(&name);
    let Some(document) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let array = js_sys::Uint8Array::from(bytes.as_slice());
    let parts = js_sys::Array::new();
    parts.push(&array);
    let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence(&parts) else {
        set_notice(&weak, format!("Couldn't prepare {name}."));
        return;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        set_notice(&weak, format!("Couldn't prepare {name}."));
        return;
    };
    if let Ok(element) = document.create_element("a") {
        if let Ok(anchor) = element.dyn_into::<web_sys::HtmlAnchorElement>() {
            anchor.set_href(&url);
            anchor.set_download(&name);
            anchor.click();
        }
    }
    // Revoked after a delay: revoking right after the click can cancel the download in some browsers.
    slint::Timer::single_shot(Duration::from_secs(60), move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// View: controller snapshot to the window (event loop only)
// ---------------------------------------------------------------------------------------------------------------------

fn show_view(ui: &AppWindow, view: &MailView) {
    let state = ui.global::<MailState>();
    let prev = SHOWN.with(|cell| cell.replace(view.clone()));

    // Always written: the controller owns these.
    state.set_state(text(&view.state));
    state.set_error(text(&view.error));
    state.set_can_send(view.can_send);
    state.set_can_create(view.can_create);
    state.set_inboxes(model(view.inboxes.iter().map(inbox_row).collect()));
    state.set_folders(model(view.folders.iter().map(folder_row).collect()));
    state.set_threads(model(view.threads.iter().map(thread_row).collect()));
    state.set_threads_loading(view.threads_loading);
    state.set_has_more(view.has_more);
    state.set_thread_id(text(&view.thread_id));
    state.set_thread_subject(text(&view.thread_subject));
    state.set_messages(model(view.messages.iter().map(message_row).collect()));
    state.set_thread_loading(view.thread_loading);
    state.set_compose_attachments(model(
        view.compose_attachments
            .iter()
            .map(attachment_row)
            .collect(),
    ));
    state.set_compose_uploading(view.compose_uploading);
    state.set_sender_options(model(sender_options(view)));
    state.set_creating(view.creating);
    state.set_create_error(text(&view.create_error));
    state.set_settings_saving(view.settings_saving);
    state.set_settings_error(text(&view.settings_error));
    state.set_labels(model(view.labels.iter().map(label_row).collect()));
    state.set_blocks(model(view.blocks.iter().map(|b| text(b)).collect()));
    state.set_selected_inbox_kind(text(
        view.inboxes
            .iter()
            .find(|i| i.selected)
            .map_or("", |i| i.kind.as_str()),
    ));
    state.set_selected_folder_id(text(
        view.folders
            .iter()
            .find(|f| f.selected)
            .map_or("", |f| f.id.as_str()),
    ));
    state.set_suggestions(model(
        view.suggestions.iter().take(5).map(contact_row).collect(),
    ));
    state.set_suggestions_field(text(&view.suggestions_field));
    state.set_contacts(model(view.contacts.iter().map(contact_row).collect()));
    state.set_contacts_error(text(&view.contacts_error));
    state.set_invite(invite_row(&view.invite));
    state.set_promote_error(text(&view.promote_error));
    state.set_promoting(view.promoting);

    // Typed text and the dialog flags: written only when the controller changed them since the last snapshot.
    if view.notice != prev.notice {
        state.set_notice(text(&view.notice));
    }
    if view.search != prev.search {
        state.set_search(text(&view.search));
    }
    if view.signature_text != prev.signature_text {
        state.set_signature_text(text(&view.signature_text));
    }
    if view.create_address != prev.create_address {
        state.set_create_address(text(&view.create_address));
    }
    if view.create_name != prev.create_name {
        state.set_create_name(text(&view.create_name));
    }
    // The compose fields go in before the dialog opens, so a new session never shows the last one's text.
    let opening = view.compose_open && !prev.compose_open;
    if opening || view.compose != prev.compose {
        push_compose(&state, &prev.compose, &view.compose, opening);
    }
    if view.compose_open != prev.compose_open {
        state.set_compose_open(view.compose_open);
    }
    if view.create_open != prev.create_open {
        state.set_create_open(view.create_open);
    }
    if view.confirm_delete_open != prev.confirm_delete_open {
        state.set_confirm_delete_open(view.confirm_delete_open);
    }
    if view.settings_open != prev.settings_open {
        state.set_settings_open(view.settings_open);
    }
    if view.contacts_search != prev.contacts_search {
        state.set_contacts_search(text(&view.contacts_search));
    }
    if view.contacts_open != prev.contacts_open {
        state.set_contacts_open(view.contacts_open);
    }
    // The event and promote forms: their text is written when the form opens (the controller clears it on close, so a
    // diff alone would keep the last session's text), and after that only when the controller changed a field.
    let opening_event = view.event_open && !prev.event_open;
    if opening_event || view.event != prev.event {
        push_event(&state, &prev.event, &view.event, opening_event);
    }
    if view.event_open != prev.event_open {
        state.set_event_open(view.event_open);
    }
    let opening_promote = view.promote_open && !prev.promote_open;
    if opening_promote || view.promote_name != prev.promote_name {
        state.set_promote_name(text(&view.promote_name));
    }
    if opening_promote || view.promote_address != prev.promote_address {
        state.set_promote_address(text(&view.promote_address));
    }
    if view.promote_open != prev.promote_open {
        state.set_promote_open(view.promote_open);
    }
}

/// Writes the event form fields the controller changed. When `whole` is set (the form just opened), every field is written.
fn push_event(
    state: &MailState<'_>,
    prev: &mail_ui::MailEventDraft,
    next: &mail_ui::MailEventDraft,
    whole: bool,
) {
    let mut slint = state.get_event();
    if whole || prev.title != next.title {
        slint.title = text(&next.title);
    }
    if whole || prev.start != next.start {
        slint.start = text(&next.start);
    }
    if whole || prev.end != next.end {
        slint.end = text(&next.end);
    }
    if whole || prev.location != next.location {
        slint.location = text(&next.location);
    }
    if whole || prev.description != next.description {
        slint.description = text(&next.description);
    }
    if whole || prev.to != next.to {
        slint.to = text(&next.to);
    }
    if whole || prev.error != next.error {
        slint.error = text(&next.error);
    }
    if whole || prev.sending != next.sending {
        slint.sending = next.sending;
    }
    state.set_event(slint);
}

/// Writes the compose fields the controller changed. When `whole` is set (a session just opened), every field is written.
fn push_compose(
    state: &MailState<'_>,
    prev: &mail_ui::MailComposeData,
    next: &mail_ui::MailComposeData,
    whole: bool,
) {
    let mut slint = state.get_compose();
    if whole || prev.from_index != next.from_index {
        slint.from_index = next.from_index;
    }
    if whole || prev.to != next.to {
        slint.to = text(&next.to);
    }
    if whole || prev.cc != next.cc {
        slint.cc = text(&next.cc);
    }
    if whole || prev.bcc != next.bcc {
        slint.bcc = text(&next.bcc);
    }
    if whole || prev.subject != next.subject {
        slint.subject = text(&next.subject);
    }
    if whole || prev.body != next.body {
        slint.body = text(&next.body);
    }
    if whole || prev.error != next.error {
        slint.error = text(&next.error);
    }
    if whole || prev.sending != next.sending {
        slint.sending = next.sending;
    }
    state.set_compose(slint);
}

/// The From choices. Select matches on value, so a value is the address, or `inbox_id|address` when two inboxes share it.
fn sender_options(view: &MailView) -> Vec<SelectItem> {
    view.senders
        .iter()
        .map(|sender| {
            let shared = view
                .senders
                .iter()
                .filter(|other| other.address.eq_ignore_ascii_case(&sender.address))
                .count()
                > 1;
            let value = if shared {
                format!("{}|{}", sender.inbox_id, sender.address)
            } else {
                sender.address.clone()
            };
            let label = if sender.name.trim().is_empty() || sender.name == sender.address {
                sender.address.clone()
            } else {
                format!("{} <{}>", sender.name, sender.address)
            };
            SelectItem {
                value: text(&value),
                label: text(&label),
                icon: SharedString::default(),
                badge: SharedString::default(),
                disabled: false,
                group: SharedString::default(),
                avatar: Default::default(),
            }
        })
        .collect()
}

fn inbox_row(row: &mail_ui::MailInboxRow) -> MailInboxRow {
    MailInboxRow {
        id: text(&row.id),
        name: text(&row.name),
        address: text(&row.address),
        kind: text(&row.kind),
        selected: row.selected,
    }
}

fn folder_row(row: &mail_ui::MailFolderRow) -> MailFolderRow {
    MailFolderRow {
        id: text(&row.id),
        label: text(&row.label),
        icon: text(&row.icon),
        selected: row.selected,
    }
}

fn thread_row(row: &mail_ui::MailThreadRow) -> MailThreadRow {
    MailThreadRow {
        id: text(&row.id),
        sender: text(&row.sender),
        subject: text(&row.subject),
        snippet: text(&row.snippet),
        date: text(&row.date),
        unread: row.unread,
        count: row.count as i32,
        selected: row.selected,
    }
}

fn attachment_row(row: &mail_ui::MailAttachmentRow) -> MailAttachmentRow {
    MailAttachmentRow {
        id: text(&row.id),
        message_id: text(&row.message_id),
        name: text(&row.name),
        size: text(&row.size),
    }
}

fn message_row(row: &mail_ui::MailMessageRow) -> MailMessageRow {
    MailMessageRow {
        id: text(&row.id),
        sender: text(&row.sender),
        address: text(&row.address),
        recipients: text(&row.recipients),
        date: text(&row.date),
        body: text(&row.body),
        starred: row.starred,
        attachments: model(row.attachments.iter().map(attachment_row).collect()),
        delivered_to: model(row.delivered_to.iter().map(|d| text(d)).collect()),
        incomplete: row.incomplete,
    }
}

fn contact_row(row: &mail_ui::MailContactRow) -> MailContactRow {
    MailContactRow {
        address: text(&row.address),
        name: text(&row.name),
        saved: row.saved,
    }
}

fn invite_row(row: &mail_ui::MailInviteData) -> MailInviteData {
    MailInviteData {
        message_id: text(&row.message_id),
        title: text(&row.title),
        when: text(&row.when),
        location: text(&row.location),
        description: text(&row.description),
        organizer: text(&row.organizer),
        attendees: text(&row.attendees),
        recurrence: text(&row.recurrence),
        status: text(&row.status),
        cancelled: row.cancelled,
        can_reply: row.can_reply,
        note: text(&row.note),
        sending: row.sending,
    }
}

fn label_row(row: &mail_ui::MailLabelRow) -> MailLabelRow {
    MailLabelRow {
        name: text(&row.name),
        color: parse_color(&row.color),
        selected: row.selected,
        applied: row.applied,
    }
}

/// A `#RRGGBB` label colour. Anything else is a neutral grey.
fn parse_color(hex: &str) -> Color {
    let digits = hex.trim().trim_start_matches('#');
    match u32::from_str_radix(digits, 16) {
        Ok(rgb) if digits.len() == 6 => {
            Color::from_rgb_u8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
        }
        _ => Color::from_rgb_u8(0x6B, 0x72, 0x80),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Window callbacks
// ---------------------------------------------------------------------------------------------------------------------

fn wire(ui: &AppWindow, controller: &MailController) {
    let state = ui.global::<MailState>();
    let weak = ui.as_weak();

    let c = controller.clone();
    state.on_opened(move || c.opened());
    let c = controller.clone();
    state.on_retry(move || c.retry());
    let c = controller.clone();
    state.on_inbox_picked(move |id| c.inbox_picked(&id));
    let c = controller.clone();
    state.on_folder_picked(move |id| c.folder_picked(&id));
    let c = controller.clone();
    state.on_search_changed(move |text| c.search_changed(&text));
    let c = controller.clone();
    state.on_thread_picked(move |id| c.thread_picked(&id));
    let c = controller.clone();
    state.on_thread_closed(move || c.thread_closed());
    let c = controller.clone();
    state.on_thread_archived(move || c.thread_archived());
    let c = controller.clone();
    state.on_thread_trashed(move || c.thread_trashed());
    let c = controller.clone();
    state.on_star_toggled(move |id, on| c.star_toggled(&id, on));
    let c = controller.clone();
    state.on_reply(move |all| c.reply(all));
    let c = controller.clone();
    state.on_forward(move || c.forward());

    let (c, w) = (controller.clone(), weak.clone());
    state.on_attachment_opened(move |message_id, attachment_id| {
        let done = w.clone();
        c.attachment_opened(
            &message_id,
            &attachment_id,
            Box::new(move |result| match result {
                Ok((name, bytes)) => download_file(done, name, bytes),
                Err(e) => set_notice(&done, e.message),
            }),
        );
    });

    let c = controller.clone();
    state.on_compose_new(move || c.compose_new());
    let c = controller.clone();
    state.on_compose_closed(move || c.compose_closed());
    let (c, w) = (controller.clone(), weak.clone());
    state.on_compose_send(move || {
        if let Some(ui) = w.upgrade() {
            c.compose_send(read_compose(&ui.global::<MailState>()));
        }
    });
    let (c, w) = (controller.clone(), weak.clone());
    state.on_compose_save(move || {
        if let Some(ui) = w.upgrade() {
            c.compose_save(read_compose(&ui.global::<MailState>()));
        }
    });
    let (c, w) = (controller.clone(), weak.clone());
    state.on_compose_attach(move || pick_attachments(c.clone(), w.clone()));
    let c = controller.clone();
    state.on_compose_attachment_removed(move |id| c.compose_attachment_removed(&id));
    let (c, w) = (controller.clone(), weak.clone());
    state.on_compose_schedule(move |text| {
        let Some(ui) = w.upgrade() else { return };
        let state = ui.global::<MailState>();
        match parse_local_time(text.as_str()) {
            Some(at) => c.compose_schedule(read_compose(&state), at),
            None => set_compose_error(&state, "Use the format YYYY-MM-DD HH:MM, local time."),
        }
    });
    let (c, w) = (controller.clone(), weak.clone());
    state.on_compose_schedule_preset(move |preset| {
        let Some(ui) = w.upgrade() else { return };
        let state = ui.global::<MailState>();
        match preset_time(preset) {
            Some(at) => c.compose_schedule(read_compose(&state), at),
            None => set_compose_error(&state, "Couldn't work out that time."),
        }
    });
    let c = controller.clone();
    state.on_schedule_cancelled(move |id| c.schedule_cancelled(&id));
    let (c, w) = (controller.clone(), weak.clone());
    state.on_compose_from_changed(move |index| {
        if let Some(ui) = w.upgrade() {
            c.compose_from_changed(index, read_compose(&ui.global::<MailState>()));
        }
    });
    let w = weak.clone();
    state.on_compose_format(move |kind, anchor, cursor| {
        let Some(ui) = w.upgrade() else { return };
        let state = ui.global::<MailState>();
        let mut data = state.get_compose();
        let body = data.body.to_string();
        let (text, start, end) = mail_ui::format_selection(
            &body,
            kind.as_str(),
            anchor.max(0) as usize,
            cursor.max(0) as usize,
        );
        data.body = text_shared(text);
        state.set_compose(data);
        state.set_compose_select_start(start as i32);
        state.set_compose_select_end(end as i32);
        // Last, so the page restores the selection after the new text is in.
        state.set_compose_select_request(state.get_compose_select_request().wrapping_add(1));
    });

    let c = controller.clone();
    state.on_create_new(move || c.create_new());
    let c = controller.clone();
    state.on_create_closed(move || c.create_closed());
    let (c, w) = (controller.clone(), weak.clone());
    state.on_create_submit(move || {
        if let Some(ui) = w.upgrade() {
            let state = ui.global::<MailState>();
            c.create_submit(
                state.get_create_address().as_str(),
                state.get_create_name().as_str(),
            );
        }
    });
    let c = controller.clone();
    state.on_delete_inbox(move || c.delete_inbox());
    let c = controller.clone();
    state.on_delete_cancelled(move || c.delete_cancelled());
    let c = controller.clone();
    state.on_delete_confirmed(move || c.delete_confirmed());
    let c = controller.clone();
    state.on_notice_dismissed(move || c.notice_dismissed());
    let c = controller.clone();
    state.on_load_more(move || c.load_more());
    let c = controller.clone();
    state.on_refresh(move || c.refresh());

    let c = controller.clone();
    state.on_settings_requested(move || c.settings_open());
    let c = controller.clone();
    state.on_settings_closed(move || c.settings_closed());
    let c = controller.clone();
    state.on_signature_saved(move |text| c.signature_save(&text));
    let c = controller.clone();
    state.on_label_added(move |name, color| c.label_add(&name, &color));
    let c = controller.clone();
    state.on_label_deleted(move |name| c.label_delete(&name));
    let c = controller.clone();
    state.on_block_added(move |pattern| c.block_add(&pattern));
    let c = controller.clone();
    state.on_block_deleted(move |pattern| c.block_delete(&pattern));
    let c = controller.clone();
    state.on_label_toggled(move |name| c.label_toggled(&name));
    let c = controller.clone();
    state.on_label_picked(move |name| c.label_picked(&name));

    // Recipients and contacts
    let c = controller.clone();
    state.on_recipient_edited(move |field, text| c.recipient_edited(&field, &text));
    let c = controller.clone();
    state.on_suggestion_picked(move |field, address| c.suggestion_picked(&field, &address));
    let c = controller.clone();
    state.on_contacts_requested(move || c.contacts_requested());
    let c = controller.clone();
    state.on_contacts_closed(move || c.contacts_closed());
    let c = controller.clone();
    state.on_contacts_search_changed(move |text| c.contacts_search_changed(&text));
    let c = controller.clone();
    state.on_contact_saved(move |address, name| c.contact_saved(&address, &name));
    let c = controller.clone();
    state.on_contact_deleted(move |address| c.contact_deleted(&address));
    let c = controller.clone();
    state.on_sender_saved(move |id| c.sender_saved(&id));

    // Invitations
    let c = controller.clone();
    state.on_invite_replied(move |id, status| c.invite_replied(&id, &status));
    let (c, w) = (controller.clone(), weak.clone());
    state.on_invite_downloaded(move |id| {
        let done = w.clone();
        c.invite_download(
            &id,
            Box::new(move |result| match result {
                Ok((name, bytes)) => download_file(done, name, bytes),
                Err(e) => set_notice(&done, e.message),
            }),
        );
    });

    // New event
    let c = controller.clone();
    state.on_event_requested(move || c.event_requested());
    let c = controller.clone();
    state.on_event_closed(move || c.event_closed());
    let (c, w) = (controller.clone(), weak.clone());
    state.on_event_sent(move || {
        let Some(ui) = w.upgrade() else { return };
        let state = ui.global::<MailState>();
        let draft = read_event(&state);
        match (parse_local_time(&draft.start), parse_local_time(&draft.end)) {
            (Some(start), Some(end)) => c.event_send(draft, start, end),
            _ => set_event_error(&state, "Use the format YYYY-MM-DD HH:MM, local time."),
        }
    });

    // Promote a catch-all address, and download the original message
    let c = controller.clone();
    state.on_promote_requested(move |address| c.promote_requested(&address));
    let c = controller.clone();
    state.on_promote_closed(move || c.promote_closed());
    let (c, w) = (controller.clone(), weak.clone());
    state.on_promote_submitted(move || {
        if let Some(ui) = w.upgrade() {
            let state = ui.global::<MailState>();
            c.promote_submit(
                state.get_promote_address().as_str(),
                state.get_promote_name().as_str(),
            );
        }
    });
    let (c, w) = (controller.clone(), weak.clone());
    state.on_original_downloaded(move |id| {
        let done = w.clone();
        c.original_download(
            &id,
            Box::new(move |result| match result {
                Ok((name, bytes)) => download_file(done, name, bytes),
                Err(e) => set_notice(&done, e.message),
            }),
        );
    });
}

/// The event form as the window holds it now, typed text included.
fn read_event(state: &MailState<'_>) -> mail_ui::MailEventDraft {
    let data = state.get_event();
    mail_ui::MailEventDraft {
        title: data.title.to_string(),
        start: data.start.to_string(),
        end: data.end.to_string(),
        location: data.location.to_string(),
        description: data.description.to_string(),
        to: data.to.to_string(),
        error: data.error.to_string(),
        sending: data.sending,
    }
}

fn set_event_error(state: &MailState<'_>, message: &str) {
    let mut data = state.get_event();
    data.error = text(message);
    state.set_event(data);
}

/// The compose data as the window holds it now, typed text included.
fn read_compose(state: &MailState<'_>) -> mail_ui::MailComposeData {
    let data = state.get_compose();
    mail_ui::MailComposeData {
        from_index: data.from_index,
        to: data.to.to_string(),
        cc: data.cc.to_string(),
        bcc: data.bcc.to_string(),
        subject: data.subject.to_string(),
        body: data.body.to_string(),
        error: data.error.to_string(),
        sending: data.sending,
    }
}

fn set_compose_error(state: &MailState<'_>, message: &str) {
    let mut data: MailComposeData = state.get_compose();
    data.error = text(message);
    state.set_compose(data);
}

// ---------------------------------------------------------------------------------------------------------------------
// Local time: the "Send later" text and presets
// ---------------------------------------------------------------------------------------------------------------------

/// UTC epoch milliseconds as `YYYY-MM-DD HH:MM` in local time, for the mail page's times. Out-of-range input is empty.
fn format_local_time(ms: f64) -> String {
    if !ms.is_finite() {
        return String::new();
    }
    chrono::Utc
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// `YYYY-MM-DD HH:MM` in local time, as epoch milliseconds.
fn parse_local_time(value: &str) -> Option<f64> {
    let naive = NaiveDateTime::parse_from_str(value.trim(), "%Y-%m-%d %H:%M").ok()?;
    local_millis(naive)
}

/// Preset 0 is tomorrow at 09:00 local time. Preset 1 is the next Monday at 09:00 local time.
fn preset_time(preset: i32) -> Option<f64> {
    let today = Local::now().date_naive();
    let days_ahead: i64 = if preset == 0 {
        1
    } else {
        let from_monday = i64::from(today.weekday().num_days_from_monday());
        match (7 - from_monday) % 7 {
            0 => 7,
            ahead => ahead,
        }
    };
    let day = NaiveDate::from_num_days_from_ce_opt(today.num_days_from_ce() + days_ahead as i32)?;
    local_millis(day.and_time(NaiveTime::from_hms_opt(9, 0, 0)?))
}

fn local_millis(naive: NaiveDateTime) -> Option<f64> {
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|time| time.timestamp_millis() as f64)
}

// ---------------------------------------------------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------------------------------------------------

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn text(value: &str) -> SharedString {
    SharedString::from(value)
}

fn text_shared(value: String) -> SharedString {
    SharedString::from(value)
}

#[cfg(test)]
mod tests {
    use super::sanitize_filename;

    #[test]
    fn keeps_ordinary_names() {
        assert_eq!(sanitize_filename("report.pdf"), "report.pdf");
        assert_eq!(sanitize_filename("C:\\docs\\a b.txt"), "a b.txt");
    }

    #[test]
    fn prefixes_reserved_device_names_with_or_without_extension() {
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("con.txt"), "_con.txt");
        assert_eq!(sanitize_filename("LPT9.tar.gz"), "_LPT9.tar.gz");
        assert_eq!(sanitize_filename("COM1"), "_COM1");
        assert_eq!(sanitize_filename("CONSOLE.txt"), "CONSOLE.txt");
    }

    #[test]
    fn drops_trailing_dots_and_spaces_even_after_a_cut() {
        assert_eq!(sanitize_filename("name. "), "name");
        assert_eq!(sanitize_filename("...   "), "attachment");
        let long = format!("{}.. ", "a".repeat(119));
        assert_eq!(sanitize_filename(&long), "a".repeat(119));
    }

    #[test]
    fn replaces_reserved_punctuation_and_keeps_the_last_part() {
        assert_eq!(sanitize_filename("a<b>c|d?.txt"), "a_b_c_d_.txt");
        assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
    }
}
