//! HTTP client for the Rimelight Space auth endpoints.
//!
//! The wire is behind [`Transport`] so tests can fake it. On native targets
//! [`ApiClient::new`] uses reqwest with rustls.

use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use space_proto::auth::{ApiError, CurrentUser, ExchangeRequest, SessionResponse};

use crate::error::ClientError;

#[cfg(not(target_arch = "wasm32"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The browser's fetch futures hold JS values and are not `Send`. A wasm32 page runs on one thread, so they need not be.
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Patch,
    Put,
    Delete,
}

/// A binary request body with its media type, for the avatar upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawBody {
    pub content_type: String,
    pub bytes: Vec<u8>,
    /// Sent as `X-File-Name` (already percent-encoded) when set. The attachment upload uses it.
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: Method,
    pub url: String,
    pub bearer: Option<String>,
    pub json_body: Option<String>,
    /// Set instead of `json_body` for a binary upload.
    pub raw_body: Option<RawBody>,
    /// Extra headers, added by the client's header provider (see [`ApiClient::with_headers`]). Sent as they are.
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    /// The body as text (lossy for binary bodies). JSON replies are parsed from this.
    pub body: String,
    /// The body as sent. The avatar GET (SP.3b) reads the image from here.
    pub bytes: Vec<u8>,
}

/// Sends one HTTP request. Implemented by reqwest on native and faked in tests.
pub trait Transport: Send + Sync {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, ClientError>>;
}

#[cfg(not(target_arch = "wasm32"))]
struct ReqwestTransport {
    client: reqwest::Client,
}

#[cfg(not(target_arch = "wasm32"))]
impl ReqwestTransport {
    /// The request without its body: method, URL, token and headers.
    fn builder(&self, request: &HttpRequest) -> reqwest::RequestBuilder {
        let mut builder = match request.method {
            Method::Get => self.client.get(&request.url),
            Method::Post => self.client.post(&request.url),
            Method::Patch => self.client.patch(&request.url),
            Method::Put => self.client.put(&request.url),
            Method::Delete => self.client.delete(&request.url),
        };
        // An empty token (a signed-out web session) sends no Authorization header at all.
        if let Some(token) = request.bearer.as_ref().filter(|token| !token.is_empty()) {
            builder = builder.bearer_auth(token);
        }
        for (name, value) in &request.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        builder
    }
}

/// Sends a built request and reads its whole body.
#[cfg(not(target_arch = "wasm32"))]
async fn send_and_read(builder: reqwest::RequestBuilder) -> Result<HttpResponse, reqwest::Error> {
    let response = builder.send().await?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await?.to_vec();
    let body = String::from_utf8_lossy(&bytes).into_owned();
    Ok(HttpResponse {
        status,
        body,
        bytes,
    })
}

/// A transport failure's text with its cause chain (reqwest's own text is only the top level, such as "error sending
/// request for url (...)"; the cause says why: refused, reset, TLS, DNS).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let line = cause.to_string();
        if !text.ends_with(&line) {
            text.push_str(": ");
            text.push_str(&line);
        }
        source = cause.source();
    }
    text
}

#[cfg(not(target_arch = "wasm32"))]
impl Transport for ReqwestTransport {
    fn send(&self, mut request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, ClientError>> {
        Box::pin(async move {
            // A GET has no body and is safe to repeat, so a failure to send or connect gets one more try after a short
            // pause (a pooled connection the server closed, or a dropped first connect). Other methods are never retried.
            let idempotent = matches!(request.method, Method::Get);
            let mut attempt = 1;
            loop {
                let mut builder = self.builder(&request);
                if let Some(body) = request.json_body.take() {
                    builder = builder
                        .header("content-type", "application/json")
                        .body(body);
                }
                if let Some(raw) = request.raw_body.take() {
                    builder = builder.header("content-type", raw.content_type);
                    if let Some(name) = raw.file_name {
                        builder = builder.header("X-File-Name", name);
                    }
                    builder = builder.body(raw.bytes);
                }
                match send_and_read(builder).await {
                    Ok(response) => return Ok(response),
                    Err(e)
                        if idempotent
                            && attempt == 1
                            && (e.is_request() || e.is_connect() || e.is_timeout()) =>
                    {
                        attempt += 1;
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    }
                    Err(e) => return Err(ClientError::Network(error_chain(&e))),
                }
            }
        })
    }
}

/// Browser transport over `fetch` (SA.6). The page's origin must be an allowed web app origin on the backend (`WEB_APP_ORIGINS`).
#[cfg(target_arch = "wasm32")]
struct WebTransport;

#[cfg(target_arch = "wasm32")]
impl Transport for WebTransport {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, ClientError>> {
        Box::pin(async move {
            let network = |e: gloo_net::Error| ClientError::Network(e.to_string());
            let builder = match request.method {
                Method::Get => gloo_net::http::Request::get(&request.url),
                Method::Post => gloo_net::http::Request::post(&request.url),
                Method::Patch => gloo_net::http::Request::patch(&request.url),
                Method::Put => gloo_net::http::Request::put(&request.url),
                Method::Delete => gloo_net::http::Request::delete(&request.url),
            };
            // An empty token (a signed-out web session) sends no Authorization header at all.
            let builder = match request.bearer.as_ref().filter(|token| !token.is_empty()) {
                Some(token) => builder.header("Authorization", &format!("Bearer {token}")),
                None => builder,
            };
            let builder = request
                .headers
                .iter()
                .fold(builder, |builder, (name, value)| {
                    builder.header(name, value)
                });
            let http = match (request.json_body, request.raw_body) {
                (Some(body), _) => builder
                    .header("Content-Type", "application/json")
                    .body(body)
                    .map_err(network)?,
                (None, Some(raw)) => {
                    // Binary bodies go to fetch as a Uint8Array.
                    let array = js_sys::Uint8Array::from(raw.bytes.as_slice());
                    let mut builder = builder.header("Content-Type", &raw.content_type);
                    if let Some(name) = &raw.file_name {
                        builder = builder.header("X-File-Name", name);
                    }
                    builder.body(array).map_err(network)?
                }
                (None, None) => builder.build().map_err(network)?,
            };
            let response = http.send().await.map_err(network)?;
            let status = response.status();
            let bytes = response.binary().await.map_err(network)?;
            let body = String::from_utf8_lossy(&bytes).into_owned();
            Ok(HttpResponse {
                status,
                body,
                bytes,
            })
        })
    }
}

/// The transport for this platform: reqwest on native, fetch in the browser.
#[cfg(not(target_arch = "wasm32"))]
fn default_transport() -> Arc<dyn Transport> {
    Arc::new(ReqwestTransport {
        client: reqwest::Client::new(),
    })
}

#[cfg(target_arch = "wasm32")]
fn default_transport() -> Arc<dyn Transport> {
    Arc::new(WebTransport)
}

/// Client for `/v1/auth/*` and `/v1/me`.
pub struct ApiClient {
    base_url: String,
    /// The path before every API path: `/v1` for Space, empty for Personal (whose paths sit under its `/api` base).
    api_prefix: String,
    transport: Arc<dyn Transport>,
    headers: Option<HeaderProvider>,
}

/// The headers a client adds to every request and WebSocket connect, read fresh each time (see [`ApiClient::with_headers`]).
type HeaderProvider = Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>;

/// `GET /v1/me` is documented as a session check. Accept either the bare
/// user or the session envelope until the backend contract settles.
#[derive(Deserialize)]
#[serde(untagged)]
enum MeReply {
    User(CurrentUser),
    Session(SessionResponse),
}

impl ApiClient {
    /// Client over the platform transport: reqwest on native, fetch in the browser.
    pub fn new(base_url: impl Into<String>, api_prefix: impl Into<String>) -> Self {
        Self::with_transport(base_url, api_prefix, default_transport())
    }

    /// Client over any transport (used by tests).
    pub fn with_transport(
        base_url: impl Into<String>,
        api_prefix: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_prefix: api_prefix.into().trim_end_matches('/').to_string(),
            transport,
            headers: None,
        }
    }

    /// Adds headers to every request this client sends, and to its live WebSocket connects. `provider` runs for each request
    /// and each connect, so a value that changes (a rotated token) is sent as it is then. Personal sends its Cloudflare Access
    /// header this way. A client without one sends no extra headers, as Space does.
    pub fn with_headers(
        mut self,
        provider: impl Fn() -> Vec<(String, String)> + Send + Sync + 'static,
    ) -> Self {
        self.headers = Some(Arc::new(provider));
        self
    }

    /// The extra headers now: empty when the client has no provider. The live socket sends them on its upgrade request.
    pub fn extra_headers(&self) -> Vec<(String, String)> {
        self.headers
            .as_ref()
            .map(|provider| provider())
            .unwrap_or_default()
    }

    /// Sends a request through the transport, with the client's extra headers added. Every request goes through here.
    pub(crate) async fn dispatch(
        &self,
        mut request: HttpRequest,
    ) -> Result<HttpResponse, ClientError> {
        request.headers.extend(self.extra_headers());
        self.transport.send(request).await
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// The full URL of an API path (`/canvases`), with the base and the version prefix.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{}{path}", self.base_url, self.api_prefix)
    }

    /// Browser URL that starts the Auth0 login through the backend.
    pub fn login_url(&self, redirect_uri: &str, code_challenge: &str, state: &str) -> String {
        format!(
            "{}{}/auth/login?redirect_uri={}&code_challenge={}&state={}",
            self.base_url,
            self.api_prefix,
            encode_query_value(redirect_uri),
            encode_query_value(code_challenge),
            encode_query_value(state),
        )
    }

    /// `POST /v1/auth/exchange`: trades the one-time code for a session.
    pub async fn exchange(
        &self,
        request: &ExchangeRequest,
    ) -> Result<SessionResponse, ClientError> {
        let body =
            serde_json::to_string(request).map_err(|e| ClientError::Protocol(e.to_string()))?;
        let reply = self
            .send(Method::Post, "/auth/exchange", None, Some(body))
            .await?;
        parse(&reply.body)
    }

    /// `GET /v1/me` with the session token.
    pub async fn me(&self, token: &str) -> Result<CurrentUser, ClientError> {
        let reply = self.send(Method::Get, "/me", Some(token), None).await?;
        match parse::<MeReply>(&reply.body)? {
            MeReply::User(user) => Ok(user),
            MeReply::Session(session) => Ok(session.user),
        }
    }

    /// `POST /v1/auth/signout` with the session token.
    pub async fn signout(&self, token: &str) -> Result<(), ClientError> {
        self.send(Method::Post, "/auth/signout", Some(token), None)
            .await
            .map(|_| ())
    }

    /// `GET /v1/health`.
    pub async fn health(&self) -> Result<(), ClientError> {
        self.send(Method::Get, "/health", None, None)
            .await
            .map(|_| ())
    }

    pub(crate) async fn send(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        json_body: Option<String>,
    ) -> Result<HttpResponse, ClientError> {
        let request = HttpRequest {
            method,
            headers: Vec::new(),
            url: self.url(path),
            bearer: bearer.map(str::to_string),
            json_body,
            raw_body: None,
        };
        let response = self.dispatch(request).await?;
        check(response)
    }

    /// Sends a binary body (the avatar upload).
    pub(crate) async fn send_raw(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        raw_body: RawBody,
    ) -> Result<HttpResponse, ClientError> {
        let request = HttpRequest {
            method,
            headers: Vec::new(),
            url: self.url(path),
            bearer: bearer.map(str::to_string),
            json_body: None,
            raw_body: Some(raw_body),
        };
        let response = self.dispatch(request).await?;
        check(response)
    }
}

/// The boundary of the multipart upload body. Fixed, since it is only used for the one file part.
const MAIL_BOUNDARY: &str = "rimelight-mail-upload";

/// The mail API's root on the Space backend. The Mail page's paths (`/inboxes`, ...) are relative to it.
fn mail_path(path: &str) -> String {
    format!("/mail{path}")
}

impl ApiClient {
    /// A JSON request to the mail API (`path` such as `/inboxes`). `body` is sent as JSON when it is `Some`. An empty
    /// reply reads as `null`. Errors carry the server's `error` code (see [`ClientError::Api`]).
    pub async fn mail_json(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<serde_json::Value, MailCallError> {
        let request = HttpRequest {
            method,
            headers: Vec::new(),
            url: self.url(&mail_path(path)),
            bearer: Some(token.to_string()),
            json_body: body,
            raw_body: None,
        };
        let reply = self.mail_send(request).await?;
        mail_value(&reply.body)
    }

    /// A JSON request to the tasks API (`path` such as `/todos?t=1`), under the `/v1` root. The paths and JSON are the ones
    /// Personal serves under `/api`. `body` is sent as JSON when it is `Some`. An empty reply reads as `null`. Errors are as
    /// [`ApiClient::mail_json`].
    pub async fn todos_json(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<serde_json::Value, MailCallError> {
        let request = HttpRequest {
            method,
            headers: Vec::new(),
            url: self.url(path),
            bearer: Some(token.to_string()),
            json_body: body,
            raw_body: None,
        };
        let reply = self.mail_send(request).await?;
        mail_value(&reply.body)
    }

    /// A JSON request to the notes API (`path` such as `/notes`, `/notebooks?id=...` or `/notebooks/entries`), under the
    /// `/v1` root. The paths and JSON are the ones Personal serves under `/api`. `body` is sent as JSON when it is `Some`.
    /// An empty reply reads as `null`. Errors are as [`ApiClient::mail_json`].
    pub async fn notes_json(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<serde_json::Value, MailCallError> {
        let request = HttpRequest {
            method,
            headers: Vec::new(),
            url: self.url(path),
            bearer: Some(token.to_string()),
            json_body: body,
            raw_body: None,
        };
        let reply = self.mail_send(request).await?;
        mail_value(&reply.body)
    }

    /// Sends a mail request. A non-2xx reply becomes [`MailCallError::Server`] with the server's JSON body kept, so the
    /// Mail page can show the details. A 401 is the session ending.
    async fn mail_send(&self, request: HttpRequest) -> Result<HttpResponse, MailCallError> {
        let response = self
            .dispatch(request)
            .await
            .map_err(MailCallError::Client)?;
        match response.status {
            200..=299 => Ok(response),
            401 => Err(MailCallError::Client(ClientError::Unauthorized)),
            status => {
                let details: serde_json::Value =
                    serde_json::from_str(&response.body).unwrap_or(serde_json::Value::Null);
                let error = details
                    .get("error")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("http_error")
                    .to_string();
                let message = details
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("HTTP {status}"));
                Err(MailCallError::Server {
                    status,
                    error,
                    message,
                    details,
                })
            }
        }
    }

    /// A multipart `POST` of one file to the mail API, in the form field `file` (the server reads that name). The reply is
    /// the stored attachment as JSON.
    pub async fn mail_upload(
        &self,
        token: &str,
        path: &str,
        filename: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<serde_json::Value, MailCallError> {
        let request = HttpRequest {
            method: Method::Post,
            headers: Vec::new(),
            url: self.url(&mail_path(path)),
            bearer: Some(token.to_string()),
            json_body: None,
            raw_body: Some(RawBody {
                content_type: format!("multipart/form-data; boundary={MAIL_BOUNDARY}"),
                bytes: multipart_file(filename, mime, &bytes),
                file_name: None,
            }),
        };
        let reply = self.mail_send(request).await?;
        mail_value(&reply.body)
    }

    /// A binary `GET` of the mail API, such as an attachment. The reply is the raw bytes.
    pub async fn mail_download(&self, token: &str, path: &str) -> Result<Vec<u8>, MailCallError> {
        let request = HttpRequest {
            method: Method::Get,
            headers: Vec::new(),
            url: self.url(&mail_path(path)),
            bearer: Some(token.to_string()),
            json_body: None,
            raw_body: None,
        };
        Ok(self.mail_send(request).await?.bytes)
    }
}

/// A failed mail call. `Server` keeps the server's whole JSON body in `details`.
#[derive(Debug)]
pub enum MailCallError {
    Client(ClientError),
    Server {
        status: u16,
        error: String,
        message: String,
        details: serde_json::Value,
    },
}

/// A mail reply's JSON, or `null` for an empty body.
fn mail_value(body: &str) -> Result<serde_json::Value, MailCallError> {
    if body.trim().is_empty() {
        return Ok(serde_json::Value::Null);
    }
    serde_json::from_str(body)
        .map_err(|e| MailCallError::Client(ClientError::Protocol(e.to_string())))
}

/// A multipart body with one file part named `file`. Quotes and line breaks are removed from the file name, so the
/// header cannot be broken.
fn multipart_file(filename: &str, mime: &str, bytes: &[u8]) -> Vec<u8> {
    let name: String = filename
        .chars()
        .filter(|c| !matches!(c, '"' | '\r' | '\n'))
        .collect();
    let head = format!(
        "--{MAIL_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n"
    );
    let mut body = Vec::with_capacity(head.len() + bytes.len() + 64);
    body.extend_from_slice(head.as_bytes());
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{MAIL_BOUNDARY}--\r\n").as_bytes());
    body
}

/// Maps HTTP status to the client error model. 401 becomes `Unauthorized`.
fn check(response: HttpResponse) -> Result<HttpResponse, ClientError> {
    match response.status {
        200..=299 => Ok(response),
        401 => Err(ClientError::Unauthorized),
        400 if is_invalid_query(&response.body) => {
            let body: QueryError = serde_json::from_str(&response.body)
                .map_err(|e| ClientError::Protocol(e.to_string()))?;
            Err(ClientError::InvalidQuery {
                message: body.message,
                start: body.span.start,
                end: body.span.end,
            })
        }
        status => match serde_json::from_str::<ApiError>(&response.body) {
            Ok(api) => Err(ClientError::Api {
                status,
                error: api.error,
                message: api.message,
            }),
            Err(_) => Err(ClientError::Api {
                status,
                error: "http_error".to_string(),
                message: format!("HTTP {status}"),
            }),
        },
    }
}

/// A 400 `invalid_query` body: the usual error shape plus the span of the offending text (decision 0028).
#[derive(Deserialize)]
struct QueryError {
    message: String,
    span: QuerySpan,
}

#[derive(Deserialize)]
struct QuerySpan {
    start: usize,
    end: usize,
}

fn is_invalid_query(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|e| e == "invalid_query")
        })
        .unwrap_or(false)
}

pub(crate) fn parse<T: DeserializeOwned>(body: &str) -> Result<T, ClientError> {
    serde_json::from_str(body).map_err(|e| ClientError::Protocol(e.to_string()))
}

/// Percent-encodes a query value (RFC 3986 unreserved characters pass through).
pub(crate) fn encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Decodes a query value: `+` is a space and `%XX` is a byte.
pub(crate) fn decode_query_value(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Splits `a=1&b=two` into decoded name/value pairs.
pub(crate) fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (decode_query_value(k), decode_query_value(v)),
            None => (decode_query_value(pair), String::new()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{ScriptedTransport, json_response};

    const USER_JSON: &str =
        r#"{"id":"u1","email":"o@example.com","display_name":"Owner","auth0_sub":null}"#;

    fn client(
        replies: Vec<Result<HttpResponse, ClientError>>,
    ) -> (ApiClient, Arc<ScriptedTransport>) {
        let transport = Arc::new(ScriptedTransport::new(replies));
        let api = ApiClient::with_transport("http://localhost:8787/", "/v1", transport.clone());
        (api, transport)
    }

    #[test]
    fn base_url_loses_trailing_slash() {
        let (api, _) = client(vec![]);
        assert_eq!(api.base_url(), "http://localhost:8787");
    }

    #[test]
    fn login_url_encodes_parameters() {
        let (api, _) = client(vec![]);
        let url = api.login_url("http://127.0.0.1:5000/callback", "abc_DEF-1", "s t/a");
        assert_eq!(
            url,
            "http://localhost:8787/v1/auth/login?redirect_uri=http%3A%2F%2F127.0.0.1%3A5000%2Fcallback&code_challenge=abc_DEF-1&state=s%20t%2Fa"
        );
    }

    #[test]
    fn query_round_trips_through_encode_and_decode() {
        let raw = "a b&c=d/é";
        assert_eq!(decode_query_value(&encode_query_value(raw)), raw);
        assert_eq!(decode_query_value("x+y%2Bz"), "x y+z");
        assert_eq!(decode_query_value("bad%zz%"), "bad%zz%");
    }

    #[test]
    fn exchange_posts_json_and_parses_session() {
        let body = format!(
            r#"{{"session_token":"tok_1","expires_at":"2026-12-15T10:00:00Z","user":{USER_JSON}}}"#
        );
        let (api, transport) = client(vec![json_response(200, &body)]);
        let request = ExchangeRequest {
            code: "code-1".to_string(),
            code_verifier: "verifier-1".to_string(),
        };
        let session = pollster::block_on(api.exchange(&request)).expect("exchange");
        assert_eq!(session.session_token, "tok_1");
        assert_eq!(session.user.email, "o@example.com");

        let sent = transport.requests();
        assert_eq!(sent[0].method, Method::Post);
        assert_eq!(sent[0].url, "http://localhost:8787/v1/auth/exchange");
        assert_eq!(sent[0].bearer, None);
        let body: ExchangeRequest =
            serde_json::from_str(sent[0].json_body.as_deref().expect("body")).expect("json");
        assert_eq!(body, request);
    }

    #[test]
    fn me_maps_401_to_unauthorized() {
        let (api, transport) = client(vec![json_response(401, "")]);
        let result = pollster::block_on(api.me("tok_old"));
        assert_eq!(result, Err(ClientError::Unauthorized));
        assert_eq!(transport.requests()[0].bearer.as_deref(), Some("tok_old"));
    }

    #[test]
    fn me_accepts_bare_user_and_session_envelope() {
        let (api, _) = client(vec![json_response(200, USER_JSON)]);
        let user = pollster::block_on(api.me("t")).expect("bare user");
        assert_eq!(user.display_name, "Owner");

        let envelope = format!(r#"{{"session_token":"t","expires_at":"x","user":{USER_JSON}}}"#);
        let (api, _) = client(vec![json_response(200, &envelope)]);
        let user = pollster::block_on(api.me("t")).expect("envelope");
        assert_eq!(user.id, "u1");
    }

    #[test]
    fn server_error_body_is_mapped() {
        let (api, _) = client(vec![json_response(
            403,
            r#"{"error":"not_employee","message":"Only employees can sign in."}"#,
        )]);
        let result = pollster::block_on(api.health());
        assert_eq!(
            result,
            Err(ClientError::Api {
                status: 403,
                error: "not_employee".to_string(),
                message: "Only employees can sign in.".to_string(),
            })
        );
    }

    #[test]
    fn network_failure_is_passed_through() {
        let (api, _) = client(vec![Err(ClientError::Network("refused".to_string()))]);
        let result = pollster::block_on(api.me("t"));
        assert_eq!(result, Err(ClientError::Network("refused".to_string())));
    }

    #[test]
    fn mail_calls_use_the_mail_root_and_upload_one_multipart_file() {
        let (api, transport) = client(vec![
            json_response(200, r#"{"inboxes":[]}"#),
            json_response(201, r#"{"id":"att_1"}"#),
        ]);
        let value =
            pollster::block_on(api.mail_json("tok", Method::Get, "/inboxes", None)).expect("json");
        assert_eq!(value["inboxes"], serde_json::json!([]));
        let stored = pollster::block_on(api.mail_upload(
            "tok",
            "/inboxes/i1/attachments",
            "a\"b.txt",
            "text/plain",
            b"hi".to_vec(),
        ))
        .expect("upload");
        assert_eq!(stored["id"], "att_1");

        let sent = transport.requests();
        assert_eq!(sent[0].url, "http://localhost:8787/v1/mail/inboxes");
        assert_eq!(sent[0].bearer.as_deref(), Some("tok"));
        let raw = sent[1].raw_body.as_ref().expect("a multipart body");
        assert_eq!(sent[1].method, Method::Post);
        assert!(
            raw.content_type
                .starts_with("multipart/form-data; boundary=")
        );
        let text = String::from_utf8_lossy(&raw.bytes);
        // The quote in the name is dropped so the header stays intact; the file part is named `file`.
        assert!(text.contains("name=\"file\"; filename=\"ab.txt\""));
        assert!(text.contains("\r\n\r\nhi\r\n"));
    }

    #[test]
    fn signout_sends_bearer() {
        let (api, transport) = client(vec![json_response(204, "")]);
        pollster::block_on(api.signout("tok")).expect("signout");
        let sent = &transport.requests()[0];
        assert_eq!(sent.url, "http://localhost:8787/v1/auth/signout");
        assert_eq!(sent.bearer.as_deref(), Some("tok"));
    }
}
