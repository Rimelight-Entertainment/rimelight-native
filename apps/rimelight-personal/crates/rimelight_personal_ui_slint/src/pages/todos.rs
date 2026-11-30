//! Glue between the shared Tasks page (`tasks_ui`) and the Personal shell: the HTTP transport of the todo endpoints, and the
//! window glue (`wire_tasks!`) for the TodosState global of `ui/pages/todos.slint`.
//!
//! The controller calls the transport on ehttp's worker thread and reports each state change through `notify`. The notify
//! callback posts the view to the Slint event loop, and only the event loop touches the window.

use std::sync::Arc;

use ehttp::{Headers, Method, Request};
use rimelight_personal_core::BearerSource;
use serde_json::Value;
use tasks_ui::{TaskError, TodoTransport};

use crate::generated::{AppWindow, TodoRow, TodoTab, TodosState};

// The Tasks page glue: `tasks_glue::TodosPage`, `show_view` and `wire`, for this window.
tasks_ui::wire_tasks!(AppWindow, TodosState, TodoRow, TodoTab);

/// The todo endpoints over HTTP, under `base` (the personal API root, for example `https://example.com/api`). Each request
/// carries the session's header when a credential is set.
struct HttpTodoTransport {
    base: String,
    credential: Arc<dyn BearerSource>,
}

/// The Tasks API for `api_base`, signing each request with the session's header.
pub fn http_api_signed(
    api_base: impl Into<String>,
    credential: Arc<dyn BearerSource>,
) -> Arc<dyn tasks_ui::TodoApi> {
    tasks_ui::api(Arc::new(HttpTodoTransport {
        base: api_base.into().trim_end_matches('/').to_owned(),
        credential,
    }))
}

impl TodoTransport for HttpTodoTransport {
    fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
        done: Box<dyn FnOnce(Result<Value, TaskError>) + Send>,
    ) {
        let url = format!("{}{}", self.base, path);
        let mut request = match method {
            "GET" => Request::get(url),
            "POST" => Request::new(Method::POST, url, Headers::new(&[])),
            "PATCH" => Request::new(Method::PATCH, url, Headers::new(&[])),
            "DELETE" => Request::new(Method::DELETE, url, Headers::new(&[])),
            other => {
                done(Err(TaskError::Transport(format!(
                    "unsupported method {other}"
                ))));
                return;
            }
        };
        if method == "GET" {
            // The web page asks for fresh data every time: no cache.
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
                Err(e) => Err(TaskError::Transport(e)),
                Ok(resp) if !resp.ok => Err(TaskError::Status {
                    code: resp.status,
                    body: String::from_utf8_lossy(&resp.bytes).into_owned(),
                }),
                // An empty reply (a PATCH or DELETE without a body) reads as null.
                Ok(resp) if resp.bytes.iter().all(u8::is_ascii_whitespace) => Ok(Value::Null),
                Ok(resp) => serde_json::from_slice::<Value>(&resp.bytes)
                    .map_err(|e| TaskError::Decode(e.to_string())),
            };
            done(outcome);
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use slint::ComponentHandle as _;
    use tasks_ui::{NewTodo, TaskError, TodoApi, TodoItem};

    use super::tasks_glue::{TodosPage, show_view};
    use super::*;

    /// A server that is down: every call is recorded and answers with an error.
    #[derive(Default)]
    struct Down {
        calls: Mutex<Vec<&'static str>>,
    }

    impl Down {
        fn record(&self, call: &'static str) {
            self.calls.lock().unwrap().push(call);
        }

        fn error() -> TaskError {
            TaskError::Status {
                code: 503,
                body: "down".to_owned(),
            }
        }
    }

    impl TodoApi for Down {
        fn list(&self, on_done: Box<dyn FnOnce(Result<Vec<TodoItem>, TaskError>) + Send>) {
            self.record("list");
            on_done(Err(Self::error()));
        }

        fn create(&self, _todo: &NewTodo, on_done: Box<dyn FnOnce(Result<(), TaskError>) + Send>) {
            self.record("create");
            on_done(Err(Self::error()));
        }

        fn set_completed(
            &self,
            _id: &str,
            _is_completed: bool,
            on_done: Box<dyn FnOnce(Result<(), TaskError>) + Send>,
        ) {
            self.record("set_completed");
            on_done(Err(Self::error()));
        }

        fn delete(&self, _id: &str, on_done: Box<dyn FnOnce(Result<(), TaskError>) + Send>) {
            self.record("delete");
            on_done(Err(Self::error()));
        }
    }

    /// Run by `pages::tests::page_scenarios`, on the thread that installed the testing backend. A failed load shows its
    /// error on the page, and the error can be dismissed.
    pub(crate) fn scenario() {
        let ui = AppWindow::new().expect("create the shell");
        let api = Arc::new(Down::default());
        let todos = TodosPage::new(&ui, api.clone());
        todos.activate();
        assert_eq!(api.calls.lock().unwrap().as_slice(), ["list"]);

        show_view(&ui, &todos.controller().view());
        let state = ui.global::<TodosState>();
        assert!(!state.get_loading());
        assert!(!state.get_error().is_empty());

        state.invoke_dismiss_error_requested();
        show_view(&ui, &todos.controller().view());
        assert!(state.get_error().is_empty());
    }
}
