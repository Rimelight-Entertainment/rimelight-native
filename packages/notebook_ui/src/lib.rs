//! The Notes and Notebooks pages, shared by Personal (`/notebook`) and Space (`/home/notebook`, `/home/notebook/:id`).
//!
//! Plain Rust for the controllers, the transport trait and the wire types, and the markup in `ui/notes.slint` and
//! `ui/notebooks.slint`. The crate depends on no app crate. Each app supplies a [`JsonTransport`] (its HTTP) and
//! registers [`UI_DIR`] as the Slint library `notebook_ui` in its build script, so its markup can
//! `import "@notebook_ui/notes.slint";`. The window glue is the `wire_notes!` and `wire_notebooks!` macros, expanded in
//! the app crate where the generated Slint types are in scope.
//!
//! - [`notes`]: the Notes controller ([`notes::NotesController`]) over [`notes::NoteApi`], and the note wire types.
//! - [`notebooks`]: the Notebooks controller ([`notebooks::NotebooksController`]) over [`notebooks::NotebookApi`], and the
//!   notebook wire types.
//!
//! The wire side is one [`JsonTransport`] per app: a JSON request to a path such as `/notes`. Personal serves the paths
//! under `/api`, Space under `/v1`, with the same JSON. A failed call is a [`WireError`] whose `Display` is the text the
//! pages show.
//!
//! Threading: the transport answers on its own thread or inline. Each controller locks its state only around reads and
//! writes, never across an API call, and calls `notify` after the lock is released. The notify callback must hand the
//! view to the UI thread itself (the glue uses `Weak::upgrade_in_event_loop`).

use serde::Serialize;

pub mod notebooks;
pub mod notes;

/// The shared markup, for an app's build script to register as the library path `notebook_ui`.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// A failed call. The messages are the ones the pages show (`Display`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    /// The request never completed (DNS, connection refused, CORS, and so on).
    Transport(String),
    /// The server answered with a non-2xx status. `body` is the reply's text.
    Status { code: u16, body: String },
    /// The reply did not match the expected shape.
    Decode(String),
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(e) => write!(f, "network error: {e}"),
            Self::Status { code, body } => write!(f, "HTTP {code}: {body}"),
            Self::Decode(e) => write!(f, "unexpected response: {e}"),
        }
    }
}

/// The answer callback of one API call. It runs on the transport's thread.
pub type Done<T> = Box<dyn FnOnce(Result<T, WireError>) + Send>;

/// One JSON request to the notes and notebooks endpoints, such as `GET /notes` or `DELETE /notes?id=...`. `path` is
/// relative to the API root the app serves (Personal: `/api`; Space: `/v1`). `body` is sent as JSON when it is `Some`.
/// A reply with an empty body is `Value::Null`. A non-2xx reply is [`WireError::Status`], with the body as text.
pub trait JsonTransport: Send + Sync {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
        done: Box<dyn FnOnce(Result<serde_json::Value, WireError>) + Send>,
    );
}

/// Sends one request through `transport` and hands its reply, decoded by `decode`, to `on_done`.
pub(crate) fn call<T: 'static>(
    transport: &dyn JsonTransport,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
    on_done: Done<T>,
    decode: fn(serde_json::Value) -> Result<T, WireError>,
) {
    transport.request(
        method,
        path,
        body,
        Box::new(move |outcome| on_done(outcome.and_then(decode))),
    );
}

/// Serializes a request body. The request structs are plain data, so this cannot fail.
pub(crate) fn to_value(value: &impl Serialize) -> serde_json::Value {
    serde_json::to_value(value).expect("request bodies are plain structs and always serialize")
}

/// The reply of a call whose body is not read (a PATCH or DELETE).
pub(crate) fn ack(_: serde_json::Value) -> Result<(), WireError> {
    Ok(())
}

/// Percent-encodes a query value (an id), keeping the unreserved characters.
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
