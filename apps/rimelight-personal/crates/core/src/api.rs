use std::fmt;
use std::ops::ControlFlow;
use std::sync::Arc;

use ehttp::streaming::Part;
use ehttp::{Headers, Method, Request};

use crate::finance::{FinanceData, decode_finances};
use crate::habits::{HabitAction, HabitData, decode_habits};
use crate::notifications::{NotificationList, NotificationRead, decode_notifications};
use crate::projects::{Card, CardPatch, NewProjectCard, Projects, decode_card, decode_projects};
use crate::todo::{
    NewDatedTodo, NewQuickTodo, NewTodo, Todo, TogglePatch, decode_ack, decode_todo, decode_todos,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq)]
pub enum ApiError {
    /// The request never completed (DNS, connection refused, CORS, etc.).
    Transport(String),
    /// The server answered with a non-2xx status.
    Status { code: u16, body: String },
    /// The body did not match the expected shape.
    Decode(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "network error: {e}"),
            Self::Status { code, body } => write!(f, "HTTP {code}: {body}"),
            Self::Decode(e) => write!(f, "unexpected response: {e}"),
        }
    }
}

/// One credential sent with every API request as a request header, for example `cf-access-token: <jwt>`.
/// One piece of a streamed `GET` ([`ApiClient::stream_get`]): the response head, the body's chunks in order, then `End`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamPart {
    /// The status, and the `Content-Length` when the server sent one.
    Head {
        status: u16,
        length: Option<u64>,
    },
    Chunk(Vec<u8>),
    End,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderToken {
    pub name: String,
    pub value: String,
}

/// Supplies the credential that [`ApiClient`] sends with each request.
///
/// It is read once per request, so a sign-out or a refreshed token takes effect at the next call. A source that returns
/// `None` sends the request without the header (the API answers as signed out). The web build returns `None`: the browser
/// sends its Cloudflare Access cookie with same-origin requests.
pub trait BearerSource: Send + Sync {
    fn credential(&self) -> Option<HeaderToken>;
}

/// Calls the personal API at `base`. Callbacks run on ehttp's worker thread (native) or the browser event loop (wasm),
/// so UI code must hand results back through shared state and call `request_repaint`.
///
/// Every API request goes through [`ApiClient::send`], which adds the bearer token when a [`BearerSource`] is set.
#[derive(Clone)]
pub struct ApiClient {
    base: String,
    bearer: Option<Arc<dyn BearerSource>>,
}

impl fmt::Debug for ApiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The bearer source is not printed: it may hold a session token.
        f.debug_struct("ApiClient")
            .field("base", &self.base)
            .field("has_bearer_source", &self.bearer.is_some())
            .finish()
    }
}

impl ApiClient {
    /// `base` is the API root, for example `http://localhost:5173/api` or `/api`.
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_owned(),
            bearer: None,
        }
    }

    /// The same client, sending the token from `source` with every request.
    pub fn with_bearer(mut self, source: Arc<dyn BearerSource>) -> Self {
        self.bearer = Some(source);
        self
    }

    pub fn list(&self, on_done: impl FnOnce(Result<Vec<Todo>, ApiError>) + Send + 'static) {
        self.send(Request::get(self.url("/todos")), decode_todos, on_done);
    }

    pub fn create(
        &self,
        title: &str,
        on_done: impl FnOnce(Result<Todo, ApiError>) + Send + 'static,
    ) {
        let body = to_json(&NewTodo { title });
        self.send(
            json_request(Method::POST, self.url("/todos"), body),
            decode_todo,
            on_done,
        );
    }

    pub fn create_dated(
        &self,
        todo: &NewDatedTodo<'_>,
        on_done: impl FnOnce(Result<Todo, ApiError>) + Send + 'static,
    ) {
        self.send(
            json_request(Method::POST, self.url("/todos"), to_json(todo)),
            decode_todo,
            on_done,
        );
    }

    /// `POST /api/todos` with the quick-create modal's body (category, priority, `isCompleted: false`).
    pub fn create_quick(
        &self,
        todo: &NewQuickTodo<'_>,
        on_done: impl FnOnce(Result<Todo, ApiError>) + Send + 'static,
    ) {
        self.send(
            json_request(Method::POST, self.url("/todos"), to_json(todo)),
            decode_todo,
            on_done,
        );
    }

    pub fn set_completed(
        &self,
        id: &str,
        is_completed: bool,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        let body = to_json(&TogglePatch { id, is_completed });
        self.send(
            json_request(Method::PATCH, self.url("/todos"), body),
            decode_ack,
            on_done,
        );
    }

    pub fn delete(&self, id: &str, on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static) {
        self.delete_by_id("/todos", id, on_done);
    }

    fn delete_by_id(
        &self,
        path: &str,
        id: &str,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        let url = format!("{}?id={}", self.url(path), percent_encode(id));
        self.send(
            Request::new(Method::DELETE, url, Headers::new(&[])),
            decode_ack,
            on_done,
        );
    }

    pub fn habits(&self, on_done: impl FnOnce(Result<HabitData, ApiError>) + Send + 'static) {
        self.send(Request::get(self.url("/habits")), decode_habits, on_done);
    }

    /// `GET /api/settings`: every setting and profile field, with the server's defaults for unset ones.
    pub fn user_settings(
        &self,
        on_done: impl FnOnce(Result<UserSettings, ApiError>) + Send + 'static,
    ) {
        self.send(
            Request::get(self.url("/settings")),
            decode_user_settings,
            on_done,
        );
    }

    /// `PATCH /api/settings`: sends only the fields set on `patch`. On success the callback gets every field as it
    /// is after the update. The server rejects an invalid value with `ApiError::Status` (400). To clear the display
    /// name or avatar, send `Some("")`.
    pub fn update_settings(
        &self,
        patch: &UserSettingsPatch<'_>,
        on_done: impl FnOnce(Result<UserSettings, ApiError>) + Send + 'static,
    ) {
        let body = to_json(patch);
        self.send(
            json_request(Method::PATCH, self.url("/settings"), body),
            decode_user_settings,
            on_done,
        );
    }

    /// `GET /api/me`: the signed-in email (from Cloudflare Access) and the profile fields.
    pub fn me(&self, on_done: impl FnOnce(Result<Me, ApiError>) + Send + 'static) {
        self.send(Request::get(self.url("/me")), decode_me, on_done);
    }

    /// `GET /api/meta`: the backend's version and build, as the setup stamped them. Used to decide whether an update is due.
    pub fn backend_meta(
        &self,
        on_done: impl FnOnce(Result<BackendMeta, ApiError>) + Send + 'static,
    ) {
        self.send(
            Request::get(self.url("/meta")),
            decode_backend_meta,
            on_done,
        );
    }

    /// `GET /api/notifications`: the newest notifications and the unread count.
    pub fn notifications(
        &self,
        on_done: impl FnOnce(Result<NotificationList, ApiError>) + Send + 'static,
    ) {
        self.send(
            Request::get(self.url("/notifications")),
            decode_notifications,
            on_done,
        );
    }

    /// `PATCH /api/notifications` with `{ "id": <id> }`: marks one notification read.
    pub fn mark_notification_read(
        &self,
        id: &str,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        let body = to_json(&NotificationRead { id });
        self.send(
            json_request(Method::PATCH, self.url("/notifications"), body),
            decode_ack,
            on_done,
        );
    }

    /// `POST /api/notifications/read-all`: marks every unread notification read. The body is empty.
    pub fn mark_all_notifications_read(
        &self,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        self.send(
            Request::new(
                Method::POST,
                self.url("/notifications/read-all"),
                Headers::new(&[]),
            ),
            decode_ack,
            on_done,
        );
    }

    /// `DELETE /api/notifications?id=<id>`.
    pub fn delete_notification(
        &self,
        id: &str,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        self.delete_by_id("/notifications", id, on_done);
    }

    pub fn finances(&self, on_done: impl FnOnce(Result<FinanceData, ApiError>) + Send + 'static) {
        self.send(
            Request::get(self.url("/finances")),
            decode_finances,
            on_done,
        );
    }

    pub fn habit_action(
        &self,
        action: &HabitAction<'_>,
        on_done: impl FnOnce(Result<HabitData, ApiError>) + Send + 'static,
    ) {
        self.send(
            json_request(Method::POST, self.url("/habits"), to_json(action)),
            decode_habits,
            on_done,
        );
    }

    /// `GET /api/projects/cards`: the signed-in user's boards, lists and cards.
    pub fn projects(&self, on_done: impl FnOnce(Result<Projects, ApiError>) + Send + 'static) {
        self.send(
            Request::get(self.url("/projects/cards")),
            decode_projects,
            on_done,
        );
    }

    /// `POST /api/projects/cards`. See the TODO on [`NewProjectCard`] about the web API's insert.
    pub fn create_project_card(
        &self,
        card: &NewProjectCard<'_>,
        on_done: impl FnOnce(Result<Card, ApiError>) + Send + 'static,
    ) {
        self.send(
            json_request(Method::POST, self.url("/projects/cards"), to_json(card)),
            decode_card,
            on_done,
        );
    }

    /// `PATCH /api/projects/cards`. Only the fields set on `patch` are sent.
    pub fn update_project_card(
        &self,
        patch: &CardPatch<'_>,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        self.send(
            json_request(Method::PATCH, self.url("/projects/cards"), to_json(patch)),
            decode_ack,
            on_done,
        );
    }

    /// `DELETE /api/projects/cards?cardId=<id>`.
    pub fn delete_project_card(
        &self,
        card_id: &str,
        on_done: impl FnOnce(Result<(), ApiError>) + Send + 'static,
    ) {
        let url = format!(
            "{}?cardId={}",
            self.url("/projects/cards"),
            percent_encode(card_id)
        );
        self.send(
            Request::new(Method::DELETE, url, Headers::new(&[])),
            decode_ack,
            on_done,
        );
    }

    /// Whether the server answers at all. Any HTTP answer counts (the unauthenticated API answers 401 or an Access
    /// redirect); only a request that never completes (offline, DNS, refused) is `false`. Sends no session token. The
    /// sign-in driver uses it for the start-up check and the periodic connection check.
    pub fn reachable(&self, on_done: impl FnOnce(bool) + Send + 'static) {
        ehttp::fetch(Request::get(self.url("/todos")), move |result| {
            on_done(result.is_ok());
        });
    }

    /// A request with any method and body, sent with the session token like every other call. `done` gets the status
    /// and the body of any HTTP answer, so the caller reads error bodies itself (the mail page does). `path` is relative
    /// to the API root. `content_type` is set when given.
    pub fn raw(
        &self,
        method: &str,
        path: &str,
        content_type: Option<&str>,
        body: Vec<u8>,
        on_done: impl FnOnce(Result<(u16, Vec<u8>), ApiError>) + Send + 'static,
    ) {
        let headers: Vec<(&str, &str)> = content_type
            .map(|value| ("Content-Type", value))
            .into_iter()
            .collect();
        self.raw_with_headers(method, path, &headers, body, on_done);
    }

    /// [`ApiClient::raw`] with explicit request headers, for callers that must set one exactly (a `Content-Length` for
    /// a raw body the server counts). The session token is added after them.
    pub fn raw_with_headers(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
        on_done: impl FnOnce(Result<(u16, Vec<u8>), ApiError>) + Send + 'static,
    ) {
        let method = match Method::parse(method) {
            Ok(method) => method,
            Err(e) => {
                on_done(Err(ApiError::Transport(e)));
                return;
            }
        };
        let mut request = Request::new(method, self.url(path), Headers::new(&[]));
        for &(name, value) in headers {
            request.headers.insert(name, value);
        }
        request.body = body;
        if let Some(source) = self.bearer.as_ref() {
            match source.credential() {
                Some(credential) => request
                    .headers
                    .headers
                    .push((credential.name, credential.value)),
                None => {
                    on_done(Err(ApiError::Status {
                        code: 401,
                        body: "no sign-in token in this session; sign in again".to_owned(),
                    }));
                    return;
                }
            }
        }
        ehttp::fetch(request, move |result| match result {
            Err(e) => on_done(Err(ApiError::Transport(e))),
            Ok(resp) => on_done(Ok((resp.status, resp.bytes))),
        });
    }

    /// A `GET` whose body streams, sent with the session token like [`ApiClient::raw`]. `on_part` gets the response head,
    /// then each body chunk as it arrives, then [`StreamPart::End`]. A drive file can be gigabytes, so the body is never
    /// held whole. Return `ControlFlow::Break` to stop the stream. A missing token or a connection failure comes as `Err`.
    /// Runs on ehttp's thread (native) or the browser loop (wasm), so UI code hands results back through shared state.
    pub fn stream_get(
        &self,
        path: &str,
        on_part: impl Fn(Result<StreamPart, ApiError>) -> ControlFlow<()> + Send + 'static,
    ) {
        let mut request = Request::get(self.url(path));
        if let Some(source) = self.bearer.as_ref() {
            match source.credential() {
                Some(credential) => request
                    .headers
                    .headers
                    .push((credential.name, credential.value)),
                None => {
                    let _ = on_part(Err(ApiError::Status {
                        code: 401,
                        body: "no sign-in token in this session; sign in again".to_owned(),
                    }));
                    return;
                }
            }
        }
        ehttp::streaming::fetch(request, move |part| match part {
            Err(message) => on_part(Err(ApiError::Transport(message))),
            Ok(Part::Response(head)) => on_part(Ok(StreamPart::Head {
                status: head.status,
                length: head
                    .headers
                    .get("content-length")
                    .and_then(|value| value.parse().ok()),
            })),
            Ok(Part::Chunk(bytes)) if bytes.is_empty() => on_part(Ok(StreamPart::End)),
            Ok(Part::Chunk(bytes)) => on_part(Ok(StreamPart::Chunk(bytes))),
        });
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// Sends an API request with the bearer token (when a source is set) and hands the decoded result to `on_done`.
    pub(crate) fn send<T: Send + 'static>(
        &self,
        mut request: Request,
        decode: impl FnOnce(&[u8]) -> Result<T, ApiError> + Send + 'static,
        on_done: impl FnOnce(Result<T, ApiError>) + Send + 'static,
    ) {
        if let Some(source) = self.bearer.as_ref() {
            match source.credential() {
                Some(credential) => request
                    .headers
                    .headers
                    .push((credential.name, credential.value)),
                None => {
                    // Without a token Access answers with its login page, which then fails to parse. Say so instead.
                    on_done(Err(ApiError::Status {
                        code: 401,
                        body: "no sign-in token in this session; sign in again".to_owned(),
                    }));
                    return;
                }
            }
        }
        send_anonymous(request, decode, on_done);
    }
}

/// The owner's settings, from `GET /api/settings` and `PATCH /api/settings`. Enum-like fields are plain strings with the
/// values the server accepts: `presence` online|away|busy, `theme` system|light|dark, `language` en|pt.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSettings {
    /// An IANA time zone name, for example `Europe/Lisbon`. `UTC` until one is set.
    pub timezone: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub presence: String,
    pub theme: String,
    pub language: String,
    /// Percent, from 50 to 200.
    pub zoom: u32,
    pub notify_tasks: bool,
    pub notify_inbox: bool,
    pub notify_digest: bool,
}

/// Body for `PATCH /api/settings`. A `None` field is not sent, so it is left as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSettingsPatch<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zoom: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_tasks: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_inbox: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_digest: Option<bool>,
}

/// The signed-in user, from `GET /api/me`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    /// The Cloudflare Access identity the request was verified with.
    pub email: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub presence: String,
}

fn decode_user_settings(bytes: &[u8]) -> Result<UserSettings, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| ApiError::Decode(e.to_string()))
}

/// The backend's release, from `GET /api/meta`. A backend from before the stamp answers without these fields, so both are
/// None.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BackendMeta {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub build: Option<String>,
}

fn decode_backend_meta(bytes: &[u8]) -> Result<BackendMeta, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| ApiError::Decode(e.to_string()))
}

fn decode_me(bytes: &[u8]) -> Result<Me, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| ApiError::Decode(e.to_string()))
}

fn to_json(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("request bodies are plain structs and always serialize")
}

pub(crate) fn json_request(method: Method, url: String, body: Vec<u8>) -> Request {
    let mut request = Request::new(
        method,
        url,
        Headers::new(&[("Content-Type", "application/json")]),
    );
    request.body = body;
    request
}

/// Sends `request` without any session token. Used for calls to other hosts (the FX rates), which must never receive the
/// bearer, and as the transport under [`ApiClient::send`].
pub(crate) fn send_anonymous<T: Send + 'static>(
    request: Request,
    decode: impl FnOnce(&[u8]) -> Result<T, ApiError> + Send + 'static,
    on_done: impl FnOnce(Result<T, ApiError>) + Send + 'static,
) {
    let url = request.url.clone();
    ehttp::fetch(request, move |result| {
        let outcome = match result {
            Err(e) => Err(ApiError::Transport(e)),
            Ok(resp) if !resp.ok => Err(ApiError::Status {
                code: resp.status,
                body: String::from_utf8_lossy(&resp.bytes).into_owned(),
            }),
            Ok(resp) => decode(&resp.bytes).map_err(|e| match e {
                ApiError::Decode(msg) => {
                    let head = String::from_utf8_lossy(&resp.bytes[..resp.bytes.len().min(80)]);
                    ApiError::Decode(format!(
                        "{msg} (GET {url}, {} bytes, starts {head:?})",
                        resp.bytes.len()
                    ))
                }
                other => other,
            }),
        };
        on_done(outcome);
    });
}

/// Encodes a query value. Todo ids are UUIDs, so only reserved characters matter.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
