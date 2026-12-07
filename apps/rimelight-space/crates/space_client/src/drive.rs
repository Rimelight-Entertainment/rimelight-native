//! The drive (Assets) transport: [`drive_ui::DriveTransport`] over the signed-in HTTP client.
//!
//! The drive page's controller and upload queue call this. Paths are the drive API's (`/drives/...`), relative to the
//! drive mount `/v1/drive`. Each request runs on a worker: a thread on native (on the client's own runtime), the page's
//! local task on the web. The reply is called once, on that worker. The session token comes from a closure read for each
//! request, so a rotated token is sent as it is then. With no session the reply is `unauthorized` and nothing is sent.
//!
//! Public files sit beside the drive at `/v1/drive-public`: [`SpaceDrive::public_base`] is that full URL, for
//! `DriveController::set_public_base`. Downloads stream through [`DriveTransport::download`] with the bearer token, so
//! no signed link is needed.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;

use audit_ui::{AuditError, AuditTransport, BytesReply, JsonReply};
#[cfg(not(target_arch = "wasm32"))]
use drive_ui::PartFile;
use drive_ui::{DriveError, DriveTransport};
use serde_json::Value;

use crate::api::{ApiClient, HttpRequest, HttpResponse, Method, RawBody};
use crate::error::ClientError;

/// The drive API's mount under the Space API root (`/v1`).
pub const DRIVE_MOUNT: &str = "/drive";

/// The public file route, under the Space API root and its version prefix (`<base>/v1/drive-public`).
const PUBLIC_MOUNT: &str = "/drive-public";

/// The session token now, or `None` when there is no session.
pub type TokenSource = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// The drive transport over the Space client.
pub struct SpaceDrive {
    api: Arc<ApiClient>,
    token: TokenSource,
}

impl SpaceDrive {
    pub fn new(api: Arc<ApiClient>, token: TokenSource) -> Self {
        Self { api, token }
    }

    /// The full URL of the public file route. `ApiClient` keeps its base (the host) and its version prefix (`/v1`) apart,
    /// so this goes through `url`, which joins them.
    pub fn public_base(&self) -> String {
        self.api.url(PUBLIC_MOUNT)
    }

    /// A `GET` of an absolute URL with the session token: a thumbnail's `thumb_url`. The reply is the body's bytes.
    pub fn get_bytes(
        &self,
        url: String,
        reply: Box<dyn FnOnce(Result<Vec<u8>, DriveError>) + Send>,
    ) {
        let Some(token) = (self.token)() else {
            reply(Err(unauthorized()));
            return;
        };
        let api = self.api.clone();
        spawn(async move {
            let request = HttpRequest {
                method: Method::Get,
                headers: Vec::new(),
                url,
                bearer: Some(token),
                json_body: None,
                raw_body: None,
            };
            let bytes = check_reply(api.dispatch(request).await).map(|response| response.bytes);
            reply(bytes);
        });
    }
}

impl DriveTransport for SpaceDrive {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let Some(method) = method_of(method) else {
            reply(Err(DriveError::new(
                None,
                None,
                "This request is not supported.",
            )));
            return;
        };
        let Some(token) = (self.token)() else {
            reply(Err(unauthorized()));
            return;
        };
        let api = self.api.clone();
        let path = path.to_string();
        spawn(async move {
            reply(json_call(&api, token, method, &path, body, None).await);
        });
    }

    fn put_bytes(
        &self,
        path: &str,
        bytes: Vec<u8>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let Some(token) = (self.token)() else {
            reply(Err(unauthorized()));
            return;
        };
        let api = self.api.clone();
        let path = path.to_string();
        let raw = RawBody {
            content_type: "application/octet-stream".to_string(),
            bytes,
            file_name: None,
        };
        spawn(async move {
            reply(json_call(&api, token, Method::Put, &path, None, Some(raw)).await);
        });
    }

    fn content_url(&self, path: &str) -> String {
        self.api.url(&format!("{DRIVE_MOUNT}{path}"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn download(
        &self,
        path: &str,
        dest: PathBuf,
        progress: Box<dyn Fn(u64, u64) + Send>,
        reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
    ) {
        let Some(token) = (self.token)() else {
            reply(Err(unauthorized()));
            return;
        };
        let api = self.api.clone();
        let url = api.url(&format!("{DRIVE_MOUNT}{path}"));
        spawn(async move {
            reply(stream_file(&api, url, token, dest, progress).await);
        });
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
}

/// Streams the body at `url` into `dest` a chunk at a time, so a large file is never held whole. The part file is
/// renamed on success; on any failure it is removed. A non-2xx reply is read whole (its error is small JSON).
#[cfg(not(target_arch = "wasm32"))]
async fn stream_file(
    api: &ApiClient,
    url: String,
    token: String,
    dest: PathBuf,
    progress: Box<dyn Fn(u64, u64) + Send>,
) -> Result<(), DriveError> {
    // One client for every download, so its pooled connections are reused (see `api::error_chain` for the error text).
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    let client = CLIENT.get_or_init(reqwest::Client::new);
    let mut request = client.get(&url).bearer_auth(&token);
    for (name, value) in api.extra_headers() {
        request = request.header(name.as_str(), value.as_str());
    }
    let mut response = request.send().await.map_err(|e| {
        DriveError::new(
            None,
            None,
            format!("The download failed: {}", crate::api::error_chain(&e)),
        )
    })?;
    let status = response.status().as_u16();
    if !(200..=299).contains(&status) {
        let bytes = response
            .bytes()
            .await
            .map(|b| b.to_vec())
            .unwrap_or_default();
        let body = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        return Err(DriveError::from_body(
            Some(status),
            &body,
            &format!("HTTP {status}"),
        ));
    }
    let total = response.content_length().unwrap_or(0);
    let mut file = PartFile::create(&dest).map_err(save_error)?;
    let mut received = 0u64;
    progress(0, total);
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        DriveError::new(
            None,
            None,
            format!(
                "The download was interrupted: {}",
                crate::api::error_chain(&e)
            ),
        )
    })? {
        file.write(&chunk).map_err(save_error)?;
        received += chunk.len() as u64;
        progress(received, total);
    }
    file.finish().map_err(save_error)
}

#[cfg(not(target_arch = "wasm32"))]
fn save_error(error: std::io::Error) -> DriveError {
    DriveError::new(None, None, format!("Could not save the file: {error}"))
}

/// The admin transport: the signed-in client for the admin pages (drive tags, roles and assignments, the drive list and the
/// audit log). Unlike [`SpaceDrive`], its paths are origin-rooted, such as `/v1/admin/drive/tags` or `/v1/drive/drives`, and
/// each one is joined to the client's base URL as it is. It implements both `drive_ui::DriveTransport` (the controllers in
/// `drive_ui::admin`) and `audit_ui::AuditTransport`. Each request runs on a worker, as in [`SpaceDrive`], and with no
/// session the reply is `unauthorized`.
pub struct SpaceAdminTransport {
    api: Arc<ApiClient>,
    token: TokenSource,
}

impl SpaceAdminTransport {
    pub fn new(api: Arc<ApiClient>, token: TokenSource) -> Self {
        Self { api, token }
    }

    /// The full URL of an origin-rooted path.
    fn absolute(&self, path: &str) -> String {
        format!("{}{path}", self.api.base_url())
    }
}

impl DriveTransport for SpaceAdminTransport {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let Some(method) = method_of(method) else {
            reply(Err(DriveError::new(
                None,
                None,
                "This request is not supported.",
            )));
            return;
        };
        let Some(token) = (self.token)() else {
            reply(Err(unauthorized()));
            return;
        };
        let api = self.api.clone();
        let url = self.absolute(path);
        spawn(async move {
            reply(json_call_at(&api, token, method, url, body, None).await);
        });
    }

    fn put_bytes(
        &self,
        path: &str,
        bytes: Vec<u8>,
        reply: Box<dyn FnOnce(Result<Value, DriveError>) + Send>,
    ) {
        let Some(token) = (self.token)() else {
            reply(Err(unauthorized()));
            return;
        };
        let api = self.api.clone();
        let url = self.absolute(path);
        let raw = RawBody {
            content_type: "application/octet-stream".to_string(),
            bytes,
            file_name: None,
        };
        spawn(async move {
            reply(json_call_at(&api, token, Method::Put, url, None, Some(raw)).await);
        });
    }

    /// The absolute URL of an origin-rooted path. The admin pages load no content URLs, so this is only the path's URL.
    fn content_url(&self, path: &str) -> String {
        self.absolute(path)
    }

    /// The admin pages never download a file, so this transport refuses.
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
            "Downloads are not supported by the admin transport.",
        )));
    }
}

impl SpaceAdminTransport {
    /// One audit request with an optional JSON body, answered with its JSON or the server's error.
    fn audit_json(&self, method: Method, path: &str, body: Option<Value>, reply: JsonReply) {
        let Some(token) = (self.token)() else {
            reply(Err(audit_error(unauthorized())));
            return;
        };
        let api = self.api.clone();
        let url = self.absolute(path);
        spawn(async move {
            let request = HttpRequest {
                method,
                headers: Vec::new(),
                url,
                bearer: Some(token),
                json_body: body.map(|value| value.to_string()),
                raw_body: None,
            };
            let result =
                check_reply(api.dispatch(request).await).map(|response| body_value(&response.body));
            reply(result.map_err(audit_error));
        });
    }
}

impl AuditTransport for SpaceAdminTransport {
    fn get(&self, path: &str, reply: JsonReply) {
        self.audit_json(Method::Get, path, None, reply);
    }

    /// The export's bytes, as sent (an export is a binary file, not text).
    fn get_bytes(&self, path: &str, reply: BytesReply) {
        let Some(token) = (self.token)() else {
            reply(Err(audit_error(unauthorized())));
            return;
        };
        let api = self.api.clone();
        let url = self.absolute(path);
        spawn(async move {
            let request = HttpRequest {
                method: Method::Get,
                headers: Vec::new(),
                url,
                bearer: Some(token),
                json_body: None,
                raw_body: None,
            };
            let result = check_reply(api.dispatch(request).await).map(|response| response.bytes);
            reply(result.map_err(audit_error));
        });
    }

    fn put(&self, path: &str, body: Value, reply: JsonReply) {
        self.audit_json(Method::Put, path, Some(body), reply);
    }

    fn post(&self, path: &str, body: Value, reply: JsonReply) {
        self.audit_json(Method::Post, path, Some(body), reply);
    }
}

/// The audit log's error for a drive error: the status, the server's code and the message.
fn audit_error(error: DriveError) -> AuditError {
    AuditError::new(error.status, error.code.as_deref(), error.message)
}

/// One request under the drive mount. The reply's JSON, or the error the server sent.
async fn json_call(
    api: &ApiClient,
    token: String,
    method: Method,
    path: &str,
    body: Option<Value>,
    raw: Option<RawBody>,
) -> Result<Value, DriveError> {
    json_call_at(
        api,
        token,
        method,
        api.url(&format!("{DRIVE_MOUNT}{path}")),
        body,
        raw,
    )
    .await
}

/// One request to a full URL. The reply's JSON, or the error the server sent.
async fn json_call_at(
    api: &ApiClient,
    token: String,
    method: Method,
    url: String,
    body: Option<Value>,
    raw: Option<RawBody>,
) -> Result<Value, DriveError> {
    let request = HttpRequest {
        method,
        headers: Vec::new(),
        url,
        bearer: Some(token),
        json_body: body.map(|value| value.to_string()),
        raw_body: raw,
    };
    let response = check_reply(api.dispatch(request).await)?;
    Ok(body_value(&response.body))
}

/// A 2xx reply, or the drive error built from the server's error body (or the status alone).
fn check_reply(result: Result<HttpResponse, ClientError>) -> Result<HttpResponse, DriveError> {
    let response = result.map_err(client_error)?;
    if (200..=299).contains(&response.status) {
        Ok(response)
    } else {
        let fallback = format!("HTTP {}", response.status);
        Err(DriveError::from_body(
            Some(response.status),
            &body_value(&response.body),
            &fallback,
        ))
    }
}

/// The JSON of a reply body. An empty or non-JSON body reads as `null`.
fn body_value(body: &str) -> Value {
    serde_json::from_str(body).unwrap_or(Value::Null)
}

fn client_error(error: ClientError) -> DriveError {
    match error {
        ClientError::Unauthorized => unauthorized(),
        other => DriveError::new(None, None, other.to_string()),
    }
}

fn unauthorized() -> DriveError {
    DriveError::new(
        Some(401),
        Some("unauthorized"),
        "Sign in again to use Assets.",
    )
}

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

/// Runs `job` off the caller: a thread on native (blocking on the client's runtime), the page's task on the web. The
/// browser's fetch futures are not `Send`, and a web page runs on one thread, so the web needs no `Send` bound.
#[cfg(target_arch = "wasm32")]
fn spawn(job: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(job);
}

/// Runs `job` off the caller on a thread, blocking on the client's runtime.
#[cfg(not(target_arch = "wasm32"))]
fn spawn(job: impl Future<Output = ()> + Send + 'static) {
    std::thread::spawn(move || {
        let _ = crate::block_on(job);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_the_controller_sends_are_known() {
        assert_eq!(method_of("GET"), Some(Method::Get));
        assert_eq!(method_of("PATCH"), Some(Method::Patch));
        assert_eq!(method_of("DELETE"), Some(Method::Delete));
        assert_eq!(method_of("HEAD"), None);
    }

    #[test]
    fn a_body_that_is_not_json_reads_as_null() {
        assert_eq!(body_value(""), Value::Null);
        assert_eq!(body_value("not json"), Value::Null);
        assert_eq!(body_value("{\"ok\":true}")["ok"], Value::Bool(true));
    }
}
