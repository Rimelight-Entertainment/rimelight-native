//! Game content (`/p/:key/content`), over a server kept in memory: the list, the form drawn from the type, a refused save and
//! a saved draft.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use slint::{ComponentHandle as _, Model as _};
use space_client::api::{ApiClient, BoxFuture, HttpRequest, HttpResponse, Method, Transport};
use space_client::error::ClientError;
use space_client::session_store::{MemorySessionStore, SessionStore as _, StoredSession};
use space_page_kit::page_data::DataSource;
use space_ui::slint_ui::{AppWindow, GameContentState, app_shell};
use space_ui::theme::ThemeMode;

const FRUIT: &str = "00000000-0000-4000-8000-000000000001";
const APPLE: &str = "00000000-0000-4000-8000-000000000002";

fn types() -> Value {
    json!([{ "id": FRUIT, "name": "Fruit", "class": "entity", "label": "Fruit", "plural": "Fruits", "key": "fruit",
        "codes": { "from": 1, "to": 9 }, "field": [
            { "id": "00000000-0000-4000-8000-000000000011", "name": "display_name", "label": "Name", "kind": "text",
              "translated": true, "required": true, "max_length": 60, "needed_by": ["client"] },
            { "id": "00000000-0000-4000-8000-000000000012", "name": "cap", "label": "Cap", "kind": "integer",
              "min": 1, "max": 99, "default": 5, "needed_by": ["api"] },
            { "id": "00000000-0000-4000-8000-000000000013", "name": "sour", "label": "Sour", "kind": "boolean",
              "needed_by": ["client"] },
            { "id": "00000000-0000-4000-8000-000000000014", "name": "icon", "label": "Icon", "kind": "image",
              "needed_by": ["client"] },
            { "id": "00000000-0000-4000-8000-000000000015", "name": "uses", "label": "Uses", "kind": "struct",
              "shape": "Use", "repeat": "list", "needed_by": ["client"] },
        ] },
        { "id": "00000000-0000-4000-8000-000000000003", "name": "Use", "class": "struct", "label": "Use", "field": [
            { "id": "00000000-0000-4000-8000-000000000031", "name": "cups", "label": "Cups", "kind": "integer",
              "required": true, "needed_by": ["client"] },
        ] }])
}

/// A PNG of 3 by 2 pixels.
fn picture() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(3, 2)
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// The server: one apple, and the last draft that was saved.
struct Server(Mutex<Value>);

impl Transport for Server {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, ClientError>> {
        if request.url.contains("/images/") {
            let bytes = picture();
            return Box::pin(async move {
                Ok(HttpResponse {
                    status: 200,
                    body: String::new(),
                    bytes,
                })
            });
        }
        let mut apple = self.0.lock().unwrap();
        let reply = if request.url.ends_with("/types") {
            json!({ "types": types(), "canEdit": true })
        } else if request.method == Method::Put {
            let sent: Value = serde_json::from_str(&request.json_body.unwrap()).unwrap();
            assert_eq!(sent["revision"], apple["revision"]);
            let revision = apple["revision"].as_i64().unwrap() + 1;
            *apple = json!({ "id": APPLE, "type": FRUIT, "key": "fruit.apple", "code": 1, "revision": revision,
                "body": sent["body"], "ready": sent["ready"], "needs_build": sent["needs_build"], "live": false,
                "draft": true, "moved": false, "updated_by": "Ada" });
            json!({ "revision": revision })
        } else {
            json!({ "records": [*apple], "next": null })
        };
        let body = reply.to_string();
        let bytes = body.clone().into_bytes();
        Box::pin(async move {
            Ok(HttpResponse {
                status: 200,
                body,
                bytes,
            })
        })
    }
}

/// Runs the window's event loop until `done`, so the answers of the workers arrive.
fn wait_for(ui: &AppWindow, done: impl Fn(&GameContentState) -> bool) {
    let start = Instant::now();
    while !done(&ui.global::<GameContentState>()) {
        assert!(start.elapsed() < Duration::from_secs(10), "it never came");
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            let _ = slint::quit_event_loop();
        });
        slint::run_event_loop_until_quit().unwrap();
        crate::support::settle();
    }
}

fn cells(state: &GameContentState) -> Vec<String> {
    let row = state.get_table_rows().row_data(0).unwrap();
    row.cells.iter().map(|c| c.to_string()).collect()
}

pub fn an_item_is_edited_and_saved() {
    crate::support::init();
    let app = app_shell::build("/home", ThemeMode::Light).expect("window builds");
    let server = Server(Mutex::new(
        json!({ "id": APPLE, "type": FRUIT, "key": "fruit.apple", "code": 1,
        "revision": 0, "body": null, "ready": false, "needs_build": false, "live": false, "draft": true, "moved": false,
        "updated_by": null }),
    ));
    let api = ApiClient::with_transport("http://test", "/v1", Arc::new(server));
    let store = MemorySessionStore::new();
    let session = StoredSession {
        session_token: "token".into(),
        ..StoredSession::default()
    };
    store.save(&session).unwrap();
    *app.data.borrow_mut() = Some(Arc::new(DataSource::new(Arc::new(api), Arc::new(store))));
    let ui = &app.ui;
    ui.invoke_content_opened("/p/GAME/content".into());
    wait_for(ui, |s| s.get_table_rows().row_count() == 1);
    let state = ui.global::<GameContentState>();
    assert_eq!(
        cells(&state),
        ["fruit.apple", "fruit.apple", "#1", "Draft", ""]
    );

    state.invoke_edit(APPLE.into());
    let field = |i: usize| state.get_fields().row_data(i).unwrap();
    assert_eq!(field(1).value, "5", "the default shows");
    assert_eq!(field(2).control, "switch");

    // A ready record must pass the checks, so nothing is sent yet.
    state.invoke_field_changed(1, "100".into());
    state.invoke_ready_changed(true);
    state.invoke_save();
    assert!(!state.get_saving());
    assert_eq!(field(0).error, "it needs a value");
    assert_eq!(field(1).error, "must be at most 99");
    assert!(state.get_form_open());

    state.invoke_field_changed(0, "Apple".into());
    state.invoke_field_changed(1, "50".into());
    state.invoke_field_changed(3, "ab".repeat(32).into());
    // A new part opens under its list.
    assert!(field(4).control == "group" && field(4).can_add);
    state.invoke_row_action(4, "add".into());
    assert_eq!((field(5).label.as_str(), field(5).open), ("1. New", true));
    state.invoke_field_changed(6, "3".into());
    state.invoke_save();
    assert!(state.get_saving());
    wait_for(ui, |s| {
        !s.get_form_open() && s.get_table_rows().row_count() == 1 && cells(s)[3] == "Ready"
    });
    assert_eq!(
        cells(&state),
        ["Apple", "fruit.apple", "#1", "Ready", "Ada"]
    );
    state.invoke_edit(APPLE.into());
    assert_eq!(field(1).value, "50");
    assert_eq!(field(5).label, "1. Cups 3");
    assert_eq!(state.get_fields().row_count(), 6, "it starts folded");
    // The image's picture arrives after the form is open.
    assert_eq!(field(3).control, "image");
    wait_for(ui, |s| {
        s.get_fields().row_data(3).unwrap().picture.size().width == 3
    });
    state.invoke_cancel();

    // The types can be looked through, and a field with parts leads to the type of its parts.
    state.invoke_select_type("types".into());
    assert_eq!(cells(&state)[..4], ["Fruit", "Fruit", "1 to 9", "5 fields"]);
    assert_eq!(state.get_headers().row_data(3).unwrap(), "Holds");
    assert!(!state.get_can_add());
    state.invoke_edit(FRUIT.into());
    let uses = state.get_table_rows().row_data(4).unwrap();
    assert_eq!(uses.cells.row_data(3).unwrap(), "List of Use");
    state.invoke_edit(uses.id);
    assert_eq!(cells(&state)[..2], ["Cups", "cups"]);
    assert!(!state.get_form_open());
}
