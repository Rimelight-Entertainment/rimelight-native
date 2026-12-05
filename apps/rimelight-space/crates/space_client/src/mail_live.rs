//! Live mail events (Space Mail, /v1/mail/events): one WebSocket per signed-in session.
//!
//! Native: the Bearer token in the handshake, no Origin. Web: a single-use ticket from POST /v1/mail/events/ticket for every
//! attempt, then a browser WebSocket to the returned path (checked to start with /v1/mail/events first).
//!
//! Every connection carries a [`Stamp`] (the session epoch and the connection's own generation). [`MailGuard::accepts`] checks
//! both, so an event from an ended session, or from an earlier connection, never reaches the window. Reconnects back off from
//! 1 to 30 seconds with jitter. A 401 ends the socket for good; the session driver's own expiry check handles the sign-out.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use crate::api::ApiClient;
#[cfg(not(target_arch = "wasm32"))]
use crate::canvas_live::live_url;
use crate::error::ClientError;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use futures_util::{SinkExt, StreamExt};
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
#[cfg(not(target_arch = "wasm32"))]
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
#[cfg(not(target_arch = "wasm32"))]
use tokio_tungstenite::tungstenite::{Error as WsError, Message, http};

/// The mail events socket, relative to the API host.
pub const EVENTS_PATH: &str = "/v1/mail/events";
/// A connect that takes longer than this is abandoned and retried.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A connection that lasted this long resets the backoff.
pub const STABLE_AFTER: Duration = Duration::from_secs(30);
/// Text frames over this size are dropped.
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

/// Reconnect delay for attempt n: 1 s doubling to 30 s, plus up to a quarter of the base as jitter (permille 0..=1000).
pub fn backoff_delay(attempt: u32, jitter_permille: u32) -> Duration {
    let base_ms = (1000u64 << attempt.min(5)).min(30_000);
    let jitter_ms = base_ms / 4 * u64::from(jitter_permille.min(1000)) / 1000;
    Duration::from_millis((base_ms + jitter_ms).min(30_000))
}

/// Random jitter in permille (0..=1000). Zero if the OS random source fails.
pub fn jitter_permille() -> u32 {
    getrandom::u32().map(|v| v % 1001).unwrap_or(0)
}

/// The backoff state of one session's socket.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    attempt: u32,
}

impl Backoff {
    pub fn next_delay(&mut self, jitter_permille: u32) -> Duration {
        let delay = backoff_delay(self.attempt, jitter_permille);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }

    /// Resets the backoff when the last connection lasted long enough to count as stable.
    pub fn settle(&mut self, connected_for: Duration) {
        if connected_for >= STABLE_AFTER {
            self.attempt = 0;
        }
    }
}

/// A ticket path is used only when it is the events route itself (optionally with a query), so a bad response cannot send
/// the connection anywhere else.
pub fn check_events_path(path: &str) -> Result<(), ClientError> {
    match path.strip_prefix(EVENTS_PATH) {
        Some("") => Ok(()),
        Some(rest) if rest.starts_with('?') => Ok(()),
        _ => Err(ClientError::Protocol(
            "unexpected mail events path".to_string(),
        )),
    }
}

/// The session epoch and the connection generation a frame was received under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub epoch: u64,
    pub generation: u64,
}

/// True when a stamp still belongs to the current session and the current connection.
pub fn is_current(stamp: Stamp, epoch_now: u64, generation_now: u64) -> bool {
    stamp.epoch == epoch_now && stamp.generation == generation_now
}

/// Shared by the socket and the window: the session epoch (bumped at each session start and end) and the latest
/// connection generation.
#[derive(Clone)]
pub struct MailGuard {
    epoch: Arc<AtomicU64>,
    generation: Arc<AtomicU64>,
}

impl MailGuard {
    pub fn new(epoch: Arc<AtomicU64>) -> Self {
        Self {
            epoch,
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Starts a connection attempt: its generation is one more than the last.
    pub fn next_stamp(&self, session: u64) -> Stamp {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        Stamp {
            epoch: session,
            generation,
        }
    }

    pub fn accepts(&self, stamp: Stamp) -> bool {
        is_current(
            stamp,
            self.epoch.load(Ordering::SeqCst),
            self.generation.load(Ordering::SeqCst),
        )
    }
}

/// What the socket reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailLiveEvent {
    /// The socket opened. `reconnect` is false for the session's first connection.
    Connected { reconnect: bool },
    /// One MailEvent as JSON.
    Text(String),
    /// An open socket was lost; a reconnect follows after the backoff.
    Disconnected,
    /// The socket stopped for good: "unauthorized" or "protocol".
    Ended { reason: String },
}

/// Receives events on the socket's thread (native) or the page (web). Callers check the stamp again on the UI thread.
pub type MailSink = Arc<dyn Fn(Stamp, MailLiveEvent) + Send + Sync>;

/// Delivers an event only while its stamp is current. Returns false when the stamp is stale.
fn deliver(guard: &MailGuard, events: &MailSink, stamp: Stamp, event: MailLiveEvent) -> bool {
    if !guard.accepts(stamp) {
        return false;
    }
    events(stamp, event);
    true
}

/// A running socket for one session. Dropping it stops it.
pub struct MailLive {
    connected: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    stop: UnboundedSender<()>,
    #[cfg(target_arch = "wasm32")]
    link: std::rc::Rc<web::Link>,
}

impl MailLive {
    /// Starts the socket for `session`. Returns at once; events arrive through `events`.
    pub fn connect(
        api: Arc<ApiClient>,
        token: String,
        session: u64,
        guard: MailGuard,
        events: MailSink,
    ) -> MailLive {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let connected = Arc::new(AtomicBool::new(false));
            let (stop, stop_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
            let flag = connected.clone();
            // A thread that cannot start leaves the mailbox to the 60-second refresh.
            let _ = std::thread::Builder::new()
                .name("mail-live".into())
                .spawn(move || {
                    if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        runtime.block_on(run(api, token, session, guard, flag, events, stop_rx));
                    }
                });
            MailLive { connected, stop }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let link = web::Link::start(api, token, session, guard, events);
            MailLive {
                connected: link.connected.clone(),
                link,
            }
        }
    }

    /// True while the socket is open. The 60-second refresh runs only while this is false.
    pub fn connected_flag(&self) -> Arc<AtomicBool> {
        self.connected.clone()
    }
}

impl Drop for MailLive {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = self.stop.send(());
        }
        #[cfg(target_arch = "wasm32")]
        self.link.halt();
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native_request(url: &str, token: &str) -> Result<http::Request<()>, ClientError> {
    let mut request = url
        .into_client_request()
        .map_err(|e| ClientError::Protocol(e.to_string()))?;
    let value = http::HeaderValue::from_str(&format!("Bearer {token}"))
        .map_err(|_| ClientError::Protocol("token is not a header value".to_string()))?;
    request
        .headers_mut()
        .insert(http::header::AUTHORIZATION, value);
    Ok(request)
}

#[cfg(not(target_arch = "wasm32"))]
async fn wait_retry(stop: &mut UnboundedReceiver<()>, backoff: &mut Backoff) -> bool {
    let delay = backoff.next_delay(jitter_permille());
    tokio::select! {
        _ = tokio::time::sleep(delay) => true,
        _ = stop.recv() => false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn run(
    api: Arc<ApiClient>,
    token: String,
    session: u64,
    guard: MailGuard,
    connected: Arc<AtomicBool>,
    events: MailSink,
    mut stop: UnboundedReceiver<()>,
) {
    let mut backoff = Backoff::default();
    let mut had_connection = false;
    loop {
        let stamp = guard.next_stamp(session);
        let url = match live_url(api.base_url(), EVENTS_PATH) {
            Ok(url) => url,
            Err(_) => {
                deliver(
                    &guard,
                    &events,
                    stamp,
                    MailLiveEvent::Ended {
                        reason: "protocol".into(),
                    },
                );
                return;
            }
        };
        let request = match native_request(&url, &token) {
            Ok(request) => request,
            Err(_) => {
                deliver(
                    &guard,
                    &events,
                    stamp,
                    MailLiveEvent::Ended {
                        reason: "protocol".into(),
                    },
                );
                return;
            }
        };
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let ws = tokio::select! {
            result = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(request)) => match result {
                Ok(connected) => connected,
                Err(_) => Err(WsError::ConnectionClosed),
            },
            _ = stop.recv() => return,
        };
        let ws = match ws {
            Ok((ws, _response)) => ws,
            Err(WsError::Http(response)) if response.status().as_u16() == 401 => {
                deliver(
                    &guard,
                    &events,
                    stamp,
                    MailLiveEvent::Ended {
                        reason: "unauthorized".into(),
                    },
                );
                return;
            }
            Err(_) => {
                if !wait_retry(&mut stop, &mut backoff).await {
                    return;
                }
                continue;
            }
        };

        let (mut sink, mut stream) = ws.split();
        let up_since = Instant::now();
        connected.store(true, Ordering::SeqCst);
        let reconnect = had_connection;
        had_connection = true;
        let open = deliver(
            &guard,
            &events,
            stamp,
            MailLiveEvent::Connected { reconnect },
        );
        // Read until the socket drops (true) or the session stops or goes stale (false).
        let dropped = open
            && loop {
                tokio::select! {
                    msg = stream.next() => match msg {
                        Some(Ok(Message::Text(text))) => {
                            if len_ok(text.len()) {
                                let event = MailLiveEvent::Text(text.as_str().to_owned());
                                if !deliver(&guard, &events, stamp, event) {
                                    break false;
                                }
                            }
                        }
                        Some(Err(_)) | Some(Ok(Message::Close(_))) | None => break true,
                        Some(Ok(_)) => {}
                    },
                    _ = stop.recv() => {
                        let _ = sink.send(Message::Close(None)).await;
                        break false;
                    }
                }
            };
        connected.store(false, Ordering::SeqCst);
        if !dropped {
            return;
        }
        backoff.settle(up_since.elapsed());
        if !deliver(&guard, &events, stamp, MailLiveEvent::Disconnected) {
            return;
        }
        if !wait_retry(&mut stop, &mut backoff).await {
            return;
        }
    }
}

/// True when a text frame is within the size limit.
fn len_ok(len: usize) -> bool {
    len <= MAX_FRAME_BYTES
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::{Cell, RefCell};
    use std::rc::{Rc, Weak};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen_futures::spawn_local;
    use web_sys::{CloseEvent, MessageEvent, WebSocket};

    use super::{
        Backoff, MailGuard, MailLiveEvent, MailSink, Stamp, check_events_path, deliver,
        jitter_permille, len_ok,
    };
    use crate::api::{ApiClient, MailCallError, Method};
    use crate::canvas_live::live_url;
    use crate::error::ClientError;

    /// Retry timers: the first attempt after a drop is always from a timer, so a dead socket never loops tightly.
    #[derive(Clone, Copy)]
    enum Due {
        Retry,
    }

    enum Failure {
        Unauthorized,
        Protocol,
        Network,
    }

    struct Socket {
        ws: WebSocket,
        _open: Closure<dyn FnMut()>,
        _message: Closure<dyn FnMut(MessageEvent)>,
        _close: Closure<dyn FnMut(CloseEvent)>,
    }

    pub struct Link {
        pub connected: Arc<AtomicBool>,
        api: Arc<ApiClient>,
        token: String,
        session: u64,
        guard: MailGuard,
        events: MailSink,
        stopped: Cell<bool>,
        attempting: Cell<bool>,
        had_connection: Cell<bool>,
        up_since_ms: Cell<f64>,
        stamp: Cell<Stamp>,
        backoff: RefCell<Backoff>,
        socket: RefCell<Option<Socket>>,
        timer: RefCell<Option<(i32, Closure<dyn FnMut()>)>>,
        /// Closures that are detached but not yet dropped (a callback must not drop itself while it runs).
        graveyard: RefCell<Vec<Box<dyn std::any::Any>>>,
        online: RefCell<Option<Closure<dyn FnMut()>>>,
        visible: RefCell<Option<Closure<dyn FnMut()>>>,
    }

    impl Link {
        pub fn start(
            api: Arc<ApiClient>,
            token: String,
            session: u64,
            guard: MailGuard,
            events: MailSink,
        ) -> Rc<Link> {
            let link = Rc::new(Link {
                connected: Arc::new(AtomicBool::new(false)),
                api,
                token,
                session,
                guard,
                events,
                stopped: Cell::new(false),
                attempting: Cell::new(false),
                had_connection: Cell::new(false),
                up_since_ms: Cell::new(0.0),
                stamp: Cell::new(Stamp {
                    epoch: session,
                    generation: 0,
                }),
                backoff: RefCell::new(Backoff::default()),
                socket: RefCell::new(None),
                timer: RefCell::new(None),
                graveyard: RefCell::new(Vec::new()),
                online: RefCell::new(None),
                visible: RefCell::new(None),
            });
            Link::listen(&link);
            Link::defer_start(&link);
            link
        }

        /// Reconnect when the browser comes back online or the page becomes visible again.
        fn listen(this: &Rc<Link>) {
            let Some(window) = web_sys::window() else {
                return;
            };
            let weak = Rc::downgrade(this);
            let online = {
                let weak: Weak<Link> = weak.clone();
                Closure::<dyn FnMut()>::new(move || {
                    if let Some(link) = weak.upgrade() {
                        Link::wake(&link);
                    }
                })
            };
            let visible = {
                let weak: Weak<Link> = weak;
                Closure::<dyn FnMut()>::new(move || {
                    if let Some(link) = weak.upgrade() {
                        if page_visible() {
                            Link::wake(&link);
                        }
                    }
                })
            };
            let _ =
                window.add_event_listener_with_callback("online", online.as_ref().unchecked_ref());
            if let Some(document) = window.document() {
                let _ = document.add_event_listener_with_callback(
                    "visibilitychange",
                    visible.as_ref().unchecked_ref(),
                );
            }
            *this.online.borrow_mut() = Some(online);
            *this.visible.borrow_mut() = Some(visible);
        }

        fn defer_start(this: &Rc<Link>) {
            let me = this.clone();
            spawn_local(async move { Link::start_attempt(&me) });
        }

        /// Starts one attempt: a ticket, then the socket. Runs from a task, never from inside one of this link's callbacks.
        fn start_attempt(this: &Rc<Link>) {
            if this.stopped.get() || this.attempting.get() || this.socket.borrow().is_some() {
                return;
            }
            this.graveyard.borrow_mut().clear();
            this.attempting.set(true);
            let stamp = this.guard.next_stamp(this.session);
            this.stamp.set(stamp);
            let me = this.clone();
            spawn_local(async move {
                let path = ticket_path(&me.api, &me.token).await;
                if me.stopped.get() {
                    return;
                }
                match path {
                    Ok(path) => Link::open(&me, stamp, &path),
                    Err(Failure::Unauthorized) => me.end(stamp, "unauthorized"),
                    Err(Failure::Protocol) => me.end(stamp, "protocol"),
                    Err(Failure::Network) => {
                        me.attempting.set(false);
                        Link::retry(&me);
                    }
                }
            });
        }

        fn open(this: &Rc<Link>, stamp: Stamp, path: &str) {
            let url = match live_url(this.api.base_url(), path) {
                Ok(url) => url,
                Err(_) => {
                    this.end(stamp, "protocol");
                    return;
                }
            };
            let ws = match WebSocket::new(&url) {
                Ok(ws) => ws,
                Err(_) => {
                    this.attempting.set(false);
                    Link::retry(this);
                    return;
                }
            };
            let weak = Rc::downgrade(this);
            let on_open = {
                let weak = weak.clone();
                Closure::<dyn FnMut()>::new(move || {
                    if let Some(link) = weak.upgrade() {
                        link.on_open(stamp);
                    }
                })
            };
            let on_message = {
                let weak = weak.clone();
                Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                    if let Some(link) = weak.upgrade() {
                        link.on_message(stamp, &event);
                    }
                })
            };
            let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |_event: CloseEvent| {
                if let Some(link) = weak.upgrade() {
                    Link::on_close(&link, stamp);
                }
            });
            ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
            ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
            *this.socket.borrow_mut() = Some(Socket {
                ws,
                _open: on_open,
                _message: on_message,
                _close: on_close,
            });
        }

        fn on_open(&self, stamp: Stamp) {
            if self.stopped.get() {
                return;
            }
            self.attempting.set(false);
            self.up_since_ms.set(js_sys::Date::now());
            self.connected.store(true, Ordering::SeqCst);
            let reconnect = self.had_connection.replace(true);
            deliver(
                &self.guard,
                &self.events,
                stamp,
                MailLiveEvent::Connected { reconnect },
            );
        }

        fn on_message(&self, stamp: Stamp, event: &MessageEvent) {
            if self.stopped.get() {
                return;
            }
            // Binary frames are ignored; so is a text frame over the size limit.
            let Some(text) = event.data().as_string() else {
                return;
            };
            if !len_ok(text.len()) {
                return;
            }
            deliver(&self.guard, &self.events, stamp, MailLiveEvent::Text(text));
        }

        fn on_close(this: &Rc<Link>, stamp: Stamp) {
            if this.stopped.get() {
                return;
            }
            this.retire_socket();
            this.attempting.set(false);
            if this.connected.swap(false, Ordering::SeqCst) {
                let up_for = Duration::from_millis(
                    (js_sys::Date::now() - this.up_since_ms.get()).max(0.0) as u64,
                );
                this.backoff.borrow_mut().settle(up_for);
                deliver(
                    &this.guard,
                    &this.events,
                    stamp,
                    MailLiveEvent::Disconnected,
                );
            }
            Link::retry(this);
        }

        fn retry(this: &Rc<Link>) {
            if this.stopped.get() {
                return;
            }
            let delay = this.backoff.borrow_mut().next_delay(jitter_permille());
            Link::arm(this, delay.as_millis() as i32, Due::Retry);
        }

        fn arm(this: &Rc<Link>, ms: i32, due: Due) {
            this.clear_timer();
            let Some(window) = web_sys::window() else {
                return;
            };
            let weak = Rc::downgrade(this);
            let callback = Closure::<dyn FnMut()>::new(move || {
                if let Some(link) = weak.upgrade() {
                    Link::timer_fired(&link, due);
                }
            });
            if let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                ms,
            ) {
                *this.timer.borrow_mut() = Some((handle, callback));
            }
        }

        fn timer_fired(this: &Rc<Link>, due: Due) {
            this.clear_timer();
            if this.stopped.get() {
                return;
            }
            match due {
                Due::Retry => Link::defer_start(this),
            }
        }

        /// Reconnects now when the socket is down and nothing is in progress.
        fn wake(this: &Rc<Link>) {
            if this.stopped.get()
                || this.connected.load(Ordering::SeqCst)
                || this.attempting.get()
                || this.socket.borrow().is_some()
            {
                return;
            }
            this.clear_timer();
            Link::defer_start(this);
        }

        fn clear_timer(&self) {
            let taken = self.timer.borrow_mut().take();
            if let Some((handle, callback)) = taken {
                if let Some(window) = web_sys::window() {
                    window.clear_timeout_with_handle(handle);
                }
                self.graveyard.borrow_mut().push(Box::new(callback));
            }
        }

        /// Detaches the socket's handlers first, then closes it. The closures wait in the graveyard, not dropped here.
        fn retire_socket(&self) {
            let socket = self.socket.borrow_mut().take();
            if let Some(socket) = socket {
                socket.ws.set_onopen(None);
                socket.ws.set_onmessage(None);
                socket.ws.set_onclose(None);
                let _ = socket.ws.close();
                self.graveyard.borrow_mut().push(Box::new(socket));
            }
        }

        fn end(&self, stamp: Stamp, reason: &str) {
            self.halt();
            deliver(
                &self.guard,
                &self.events,
                stamp,
                MailLiveEvent::Ended {
                    reason: reason.to_owned(),
                },
            );
        }

        /// Stops for good: handlers removed, socket closed, timers and listeners cleared.
        pub fn halt(&self) {
            self.stopped.set(true);
            self.attempting.set(false);
            self.connected.store(false, Ordering::SeqCst);
            self.retire_socket();
            self.clear_timer();
            let online = self.online.borrow_mut().take();
            let visible = self.visible.borrow_mut().take();
            let mut yard = self.graveyard.borrow_mut();
            if let Some(window) = web_sys::window() {
                if let Some(online) = &online {
                    let _ = window.remove_event_listener_with_callback(
                        "online",
                        online.as_ref().unchecked_ref(),
                    );
                }
                if let (Some(document), Some(visible)) = (window.document(), &visible) {
                    let _ = document.remove_event_listener_with_callback(
                        "visibilitychange",
                        visible.as_ref().unchecked_ref(),
                    );
                }
            }
            if let Some(online) = online {
                yard.push(Box::new(online));
            }
            if let Some(visible) = visible {
                yard.push(Box::new(visible));
            }
        }
    }

    fn page_visible() -> bool {
        web_sys::window()
            .and_then(|w| w.document())
            .map(|d| !d.hidden())
            .unwrap_or(false)
    }

    /// The events path from a fresh single-use ticket. The path is checked before it is used; the ticket is never logged.
    async fn ticket_path(api: &ApiClient, token: &str) -> Result<String, Failure> {
        let reply = api
            .mail_json(token, Method::Post, "/events/ticket", None)
            .await
            .map_err(|e| match e {
                MailCallError::Client(ClientError::Unauthorized) => Failure::Unauthorized,
                MailCallError::Client(ClientError::Protocol(_)) => Failure::Protocol,
                _ => Failure::Network,
            })?;
        let path = reply
            .get("path")
            .and_then(|p| p.as_str())
            .ok_or(Failure::Protocol)?;
        check_events_path(path).map_err(|_| Failure::Protocol)?;
        Ok(path.to_owned())
    }

    use std::time::Duration;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_runs_from_one_to_thirty_seconds() {
        assert_eq!(backoff_delay(0, 0), Duration::from_secs(1));
        assert_eq!(backoff_delay(1, 0), Duration::from_secs(2));
        assert_eq!(backoff_delay(5, 0), Duration::from_secs(30));
        assert_eq!(backoff_delay(20, 0), Duration::from_secs(30));
        // Jitter adds at most a quarter of the base, never past 30 s.
        assert_eq!(backoff_delay(0, 1000), Duration::from_millis(1250));
        assert_eq!(backoff_delay(5, 1000), Duration::from_secs(30));
    }

    #[test]
    fn backoff_resets_only_after_a_stable_connection() {
        let mut backoff = Backoff::default();
        assert_eq!(backoff.next_delay(0), Duration::from_secs(1));
        assert_eq!(backoff.next_delay(0), Duration::from_secs(2));
        backoff.settle(Duration::from_secs(5));
        assert_eq!(backoff.next_delay(0), Duration::from_secs(4));
        backoff.settle(STABLE_AFTER);
        assert_eq!(backoff.next_delay(0), Duration::from_secs(1));
    }

    #[test]
    fn only_the_events_route_is_accepted() {
        assert!(check_events_path("/v1/mail/events").is_ok());
        assert!(check_events_path("/v1/mail/events?ticket=abc").is_ok());
        assert!(check_events_path("//evil.example/v1/mail/events?ticket=x").is_err());
        assert!(check_events_path("https://evil.example/v1/mail/events").is_err());
        assert!(check_events_path("/v1/mail/eventsX").is_err());
        assert!(check_events_path("/v1/mail/events/ticket").is_err());
        assert!(check_events_path("/v1/mail/events/../x").is_err());
    }

    #[test]
    fn a_stamp_is_current_only_for_its_epoch_and_generation() {
        let epoch = Arc::new(AtomicU64::new(3));
        let guard = MailGuard::new(epoch.clone());
        let first = guard.next_stamp(3);
        assert!(guard.accepts(first));
        let second = guard.next_stamp(3);
        assert!(!guard.accepts(first));
        assert!(guard.accepts(second));
        epoch.fetch_add(1, Ordering::SeqCst);
        assert!(!guard.accepts(second));
        assert!(!is_current(
            Stamp {
                epoch: 3,
                generation: 2
            },
            4,
            2
        ));
    }
}
