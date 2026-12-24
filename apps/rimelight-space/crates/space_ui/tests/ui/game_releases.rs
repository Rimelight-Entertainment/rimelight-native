//! Game releases (`/p/:key/content/releases`), over a server kept in memory: a candidate from a ready draft, its approval, the
//! test slot and going live.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use game_content::{Record, canonical};
use serde_json::{Value, json};
use slint::{ComponentHandle as _, Model as _};
use space_client::api::{ApiClient, BoxFuture, HttpRequest, HttpResponse, Method, Transport};
use space_client::error::ClientError;
use space_client::session_store::{MemorySessionStore, SessionStore as _, StoredSession};
use space_page_kit::page_data::DataSource;
use space_ui::slint_ui::{AppWindow, GameReleasesState, app_shell};
use space_ui::theme::ThemeMode;

const FRUIT: &str = "00000000-0000-4000-8000-000000000001";
const NAME: &str = "00000000-0000-4000-8000-000000000011";
const APPLE: &str = "00000000-0000-4000-8000-000000000002";

fn types() -> Value {
    json!([{ "id": FRUIT, "name": "Fruit", "class": "entity", "label": "Fruit", "plural": "Fruits", "key": "fruit",
        "codes": { "from": 1, "to": 9 }, "field": [
            { "id": NAME, "name": "display_name", "label": "Name", "kind": "text", "translated": true, "required": true,
              "max_length": 60, "needed_by": ["client"] },
        ] }])
}

/// The server: one apple as a ready draft, and the status of the release made from it. Empty before there is one.
#[derive(Default)]
struct Server {
    status: Mutex<String>,
    in_test: Mutex<bool>,
}

fn apple() -> Value {
    let record: Record = serde_json::from_value(
        json!({ "id": APPLE, "type": FRUIT, "key": "fruit.apple", "code": 1,
        "values": { NAME: { "text": { "en": "Apple" } } } }),
    )
    .unwrap();
    let body = record.canonical().unwrap();
    json!({ "hash": canonical::sha256(body.as_bytes()), "body": body })
}

impl Server {
    fn reply(&self, request: &HttpRequest) -> Value {
        let mut status = self.status.lock().unwrap();
        let mut in_test = self.in_test.lock().unwrap();
        // The shell asks for other things too, which this test has no answer for.
        let Some((_, path)) = request.url.split_once("grand-tale") else {
            return json!({});
        };
        if request.method == Method::Put {
            assert!(path.starts_with("/packs/"));
            return json!({});
        }
        if request.method == Method::Post {
            let sent: Value = serde_json::from_str(request.json_body.as_ref().unwrap()).unwrap();
            match path {
                "/dev-builds" => {
                    assert_eq!(sent["branch"], Value::Null);
                    return json!({ "release": "dev-7" });
                }
                "/releases" => {
                    assert_eq!(sent["records"][0]["id"], APPLE);
                    *status = "candidate".into();
                }
                "/releases/1/approve" => *status = "approved".into(),
                "/releases/1/test" => {
                    assert_eq!(sent["slot"], "next");
                    *in_test = true;
                }
                "/releases/1/live" => {
                    assert_eq!(sent["version"], "0.1.0");
                    (*status, *in_test) = ("live".into(), false);
                }
                other => panic!("nothing is at {other}"),
            }
            return json!({ "id": 1, "release": "0.1.0-rc.1" });
        }
        match path {
            "/releases" => {
                let rows = if status.is_empty() {
                    json!([])
                } else {
                    json!([{ "id": 1, "version": "0.1.0", "rc": 1, "status": *status, "class": "game",
                        "reasons": ["it is the first release"], "base_id": null, "restores": null, "records": 1,
                        "outdated": false, "created_at": "2026-12-23T10:00:00.000Z", "created_by": "Ada" }])
                };
                json!({ "live": (*status == "live").then_some(1), "hotfix": null, "next": in_test.then_some(1), "dev": null,
                    "can_build": true, "can_approve": true, "can_release": true, "can_make": true,
                    "last_backup": null, "releases": rows })
            }
            "/releases/1/contents" => {
                json!({ "types": types(), "languages": [], "records": [apple()], "unseen": [], "next": null })
            }
            "/contents" => {
                let mut draft = apple();
                draft["ready"] = json!(true);
                draft["needs_build"] = json!(false);
                json!({ "types": types(), "live": null, "languages": [], "unseen": [], "next": null,
                    "records": [{ "live": null, "draft": draft }] })
            }
            other => panic!("nothing is at {other}"),
        }
    }
}

impl Transport for Server {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, ClientError>> {
        let body = self.reply(&request).to_string();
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

/// Runs the window's event loop until the page is idle and `done`.
fn wait_for(ui: &AppWindow, done: impl Fn(&GameReleasesState) -> bool) {
    let start = Instant::now();
    let idle = |s: &GameReleasesState| !s.get_busy() && done(s);
    while !idle(&ui.global::<GameReleasesState>()) {
        assert!(start.elapsed() < Duration::from_secs(10), "it never came");
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(20));
            let _ = slint::quit_event_loop();
        });
        slint::run_event_loop_until_quit().unwrap();
        crate::support::settle();
    }
}

pub fn a_draft_goes_live_step_by_step() {
    crate::support::init();
    let app = app_shell::build("/home", ThemeMode::Light).expect("window builds");
    let api = ApiClient::with_transport("http://test", "/v1", Arc::new(Server::default()));
    let store = MemorySessionStore::new();
    let session = StoredSession {
        session_token: "token".into(),
        ..StoredSession::default()
    };
    store.save(&session).unwrap();
    *app.data.borrow_mut() = Some(Arc::new(DataSource::new(Arc::new(api), Arc::new(store))));
    let ui = &app.ui;
    ui.invoke_content_opened("/p/GAME/content/releases".into());
    wait_for(ui, |s| s.get_can_make());
    let state = ui.global::<GameReleasesState>();
    assert_eq!(state.get_table_rows().row_count(), 0);

    // Dev takes every draft, without a release.
    state.invoke_build_dev();
    wait_for(ui, |s| s.get_review_title() == "Dev has dev-7");
    assert_eq!(state.get_summary(), "Every draft is in it.");
    state.invoke_cancel();

    state.invoke_new_release();
    wait_for(ui, |s| s.get_review_open());
    let change = state.get_changes().row_data(0).unwrap();
    assert_eq!(
        (change.kind.as_str(), change.title.as_str()),
        ("New", "Apple, fruit.apple")
    );
    assert!(state.get_action_ready());

    // With the only draft left out there is nothing to release.
    state.invoke_include(APPLE.into(), false);
    assert!(!state.get_action_ready());
    assert_eq!(state.get_problems(), "Nothing is ready to release.");
    state.invoke_include(APPLE.into(), true);
    assert!(state.get_action_ready());

    for (label, title) in [
        ("Make release", "0.1.0-rc.1 · To review"),
        ("Approve", "0.1.0-rc.1 · Approved"),
        ("Put in test", "0.1.0-rc.1 · In test: next"),
        ("Put live", "0.1.0 · Live"),
    ] {
        assert_eq!(state.get_action_label(), label);
        assert_eq!(
            state.get_confirm_version(),
            if label == "Put live" { "0.1.0" } else { "" }
        );
        state.invoke_act();
        assert!(state.get_busy());
        wait_for(ui, |s| s.get_review_title() == title);
    }
    assert_eq!(state.get_action_label(), "", "nothing is left to do");
    state.invoke_cancel();
    let row = state.get_table_rows().row_data(0).unwrap();
    assert_eq!(row.cells.row_data(2).unwrap(), "Live");
    assert!(state.get_note().starts_with("There is no full backup yet."));
}
