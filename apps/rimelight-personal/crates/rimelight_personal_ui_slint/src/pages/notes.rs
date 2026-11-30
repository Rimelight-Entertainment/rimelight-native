//! Glue between the shared Notes page (`notebook_ui`) and the Personal shell: the HTTP transport of the notes and notebook
//! endpoints, and the window glue (`wire_notes!`) for the NotesState global of `ui/pages/notes.slint`.
//!
//! The controller calls the transport on ehttp's worker thread and reports each state change through `notify`. The notify
//! callback posts the view to the Slint event loop, and only the event loop touches the window.

use std::sync::Arc;

use ehttp::{Headers, Method, Request};
use notebook_ui::{JsonTransport, WireError};
use rimelight_personal_core::BearerSource;
use serde_json::Value;

use crate::generated::{AppWindow, NoteCard, NotesState};

// The Notes page glue: `notes_glue::NotesPage`, `show_view` and `wire`, for this window.
notebook_ui::wire_notes!(AppWindow, NotesState, NoteCard);

/// The notes and notebook endpoints over HTTP, under `base` (the personal API root, for example
/// `https://example.com/api`). Each request carries the session's header when a credential is set.
struct HttpJsonTransport {
    base: String,
    credential: Arc<dyn BearerSource>,
}

/// The JSON transport of the Notes and Notebooks pages for `api_base`, signing each request with the session's header.
pub fn http_transport(
    api_base: impl Into<String>,
    credential: Arc<dyn BearerSource>,
) -> Arc<dyn JsonTransport> {
    Arc::new(HttpJsonTransport {
        base: api_base.into().trim_end_matches('/').to_owned(),
        credential,
    })
}

impl JsonTransport for HttpJsonTransport {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        done: Box<dyn FnOnce(Result<Value, WireError>) + Send>,
    ) {
        let url = format!("{}{}", self.base, path);
        let mut request = match method {
            "GET" => Request::get(url),
            "POST" => Request::new(Method::POST, url, Headers::new(&[])),
            "PATCH" => Request::new(Method::PATCH, url, Headers::new(&[])),
            "DELETE" => Request::new(Method::DELETE, url, Headers::new(&[])),
            other => {
                done(Err(WireError::Transport(format!(
                    "unsupported method {other}"
                ))));
                return;
            }
        };
        if method == "GET" {
            // The page asks for fresh data every time: no cache.
            request.headers =
                Headers::new(&[("Cache-Control", "no-store, no-cache, must-revalidate")]);
        }
        if let Some(value) = body {
            request.headers = Headers::new(&[("Content-Type", "application/json")]);
            request.body = value.to_string().into_bytes();
        }
        if let Some(token) = self.credential.credential() {
            request.headers.insert(token.name, token.value);
        }
        ehttp::fetch(request, move |result| {
            let outcome = match result {
                Err(e) => Err(WireError::Transport(e)),
                Ok(resp) if !resp.ok => Err(WireError::Status {
                    code: resp.status,
                    body: String::from_utf8_lossy(&resp.bytes).into_owned(),
                }),
                // An empty reply (a PATCH or DELETE without a body) reads as null.
                Ok(resp) if resp.bytes.iter().all(u8::is_ascii_whitespace) => Ok(Value::Null),
                Ok(resp) => serde_json::from_slice::<Value>(&resp.bytes)
                    .map_err(|e| WireError::Decode(e.to_string())),
            };
            done(outcome);
        });
    }
}
