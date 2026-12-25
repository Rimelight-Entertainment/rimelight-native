//! Game releases (`/p/:key/content/releases`), over a server kept in memory: a candidate from a ready draft, its approval, the
//! test slot and going live. Then its patch notes, opening the wiki, what players suggest about it and the decks they share.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use game_content::{Record, canonical};
use serde_json::{Value, json};
use slint::{ComponentHandle as _, Model as _};
use space_client::api::{ApiClient, BoxFuture, HttpRequest, HttpResponse, Method, Transport};
use space_client::error::ClientError;
use space_client::session_store::{MemorySessionStore, SessionStore as _, StoredSession};
use space_page_kit::page_data::DataSource;
use space_ui::slint_ui::{
    AppWindow, GameReleasesState, GameSharedState, GameSuggestionsState, app_shell,
};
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
    /// The patch notes that were saved.
    notes: Mutex<Value>,
    opened: Mutex<bool>,
    /// Whether the one running server was told to finish.
    finishing: Mutex<bool>,
    /// The emergency steps that were sent, with their bodies.
    emergency: Mutex<Vec<(String, Value)>>,
    /// The status of the one suggestion there is.
    suggestion: Mutex<String>,
    /// What was decided about the one shared deck.
    shared: Mutex<Option<Value>>,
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
        let mut notes = self.notes.lock().unwrap();
        let mut opened = self.opened.lock().unwrap();
        let mut suggestion = self.suggestion.lock().unwrap();
        if request.method == Method::Put && path == "/releases/1/notes" {
            assert_eq!(*status, "candidate");
            *notes = serde_json::from_str(request.json_body.as_ref().unwrap()).unwrap();
            return notes.clone();
        }
        if path == "/releases/1/files" {
            return json!({ "left": 0 });
        }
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
                "/public" => {
                    assert_eq!(sent["version"], "0.1.0");
                    *opened = true;
                }
                "/servers/s1/finish" => {
                    assert_eq!(sent["minutes"], 10);
                    *self.finishing.lock().unwrap() = true;
                }
                "/suggestions/s1" => {
                    assert_eq!(sent["draft"], "fruit.apple");
                    *suggestion = sent["status"].as_str().unwrap().into();
                }
                "/builds/bcdf2345/decide" => *self.shared.lock().unwrap() = Some(sent),
                "/releases/1/revoke" | "/blocks" | "/blocks/4/lift" | "/maintenance"
                | "/maintenance/open" => {
                    let step = (path.to_string(), sent);
                    self.emergency.lock().unwrap().push(step);
                }
                other => panic!("nothing is at {other}"),
            }
            return json!({ "id": 1, "release": "0.1.0-rc.1" });
        }
        let emergency = self.emergency.lock().unwrap();
        let last = |ends: [&str; 2]| {
            let found = emergency
                .iter()
                .rev()
                .find(|s| ends.contains(&s.0.as_str()));
            found.map(|s| s.0.clone()).unwrap_or_default()
        };
        match path {
            "/blocks" => {
                let one = json!({ "id": 4, "release": null, "record": "fruit.apple", "reason": "Too many",
                    "created_at": "2026-12-24T10:00:00.000Z", "created_by": "Ada" });
                let blocked = last(["/blocks", "/blocks/4/lift"]) == "/blocks";
                json!({ "blocks": if blocked { json!([one]) } else { json!([]) } })
            }
            "/releases" => {
                let revoked = !last(["/releases/1/revoke"; 2]).is_empty();
                let closed = last(["/maintenance", "/maintenance/open"]) == "/maintenance";
                let rows = if status.is_empty() {
                    json!([])
                } else {
                    json!([{ "id": 1, "version": "0.1.0", "rc": 1, "status": *status, "class": "game",
                        "reasons": ["it is the first release"], "base_id": null, "restores": null, "records": 1,
                        "outdated": false, "blocked": false, "revoke_reason": revoked.then_some("It breaks trees"),
                        "revoked_at": revoked.then_some("2026-12-24T10:00:00.000Z"), "created_at": "2026-12-23T10:00:00.000Z", "created_by": "Ada",
                        "notes": if notes.is_null() { json!({}) } else { notes.clone() } }])
                };
                json!({ "live": (*status == "live").then_some(1), "hotfix": null, "next": in_test.then_some(1), "dev": null,
                    "can_build": true, "can_approve": true, "can_release": true, "can_make": true,
                    "maintenance": closed.then(|| json!({ "release": null, "switched": false, "minutes_left": 5 })),
                    "last_backup": null, "opened": opened.then_some("0.1.0"), "releases": rows })
            }
            "/servers" => {
                let by = self.finishing.lock().unwrap().then_some(1);
                json!({ "can_finish": true,
                    "servers": [{ "id": "s1", "environment": "live", "channel": "live", "label": "Main", "build": "0.1.0",
                        "release": "0.1.0", "players": 3, "fallback": false, "finishing": false, "finish_by": by, "silent": false }],
                    "builds": [{ "release": "0.1.0", "created_at": "2026-12-23T10:00:00.000Z", "created_by": "Ada" }] })
            }
            "/releases/1/contents" => {
                json!({ "types": types(), "languages": [], "records": [apple()], "unseen": [], "next": null })
            }
            _ if path.starts_with("/builds?") => {
                let removed = self.shared.lock().unwrap().is_some();
                let one = json!({ "address": "bcdf2345", "kind": "deck", "pictures": [], "name": "Wolves", "notes": "Be quick.", "version": "0.1.0",
                    "visibility": "everyone", "updated_at": "2026-12-23T10:00:00.000Z", "featured": false,
                    "removed_reason": removed.then_some("Spam"), "author": "Bo", "about": "", "blocked": removed,
                    "reports": if removed { json!([]) } else { json!([{ "kind": "spam", "text": "Gold" }]) } });
                let wanted = if removed {
                    "/builds?view=removed&q=wo%20lf"
                } else {
                    "/builds?view=reported&q="
                };
                json!({ "reported": u32::from(!removed), "builds": if path == wanted { json!([one]) } else { json!([]) } })
            }
            _ if path.starts_with("/suggestions?") => {
                let now = if suggestion.is_empty() {
                    "new"
                } else {
                    suggestion.as_str()
                };
                let one = json!({ "id": "s1", "key": "fruit.apple", "name": "Apple", "version": "0.1.0", "language": "en",
                    "part": "Name", "seen": "Apple", "text": "It is a pear.", "status": now, "reason": null,
                    "released_in": null, "created_at": "2026-12-23T10:00:00.000Z", "draft": null, "player": "Bo",
                    "decided_by": null });
                let listed = path == format!("/suggestions?status={now}&skip=0");
                json!({ "can_decide": true, "counts": { now: 1 }, "next": null,
                    "suggestions": if listed { json!([one]) } else { json!([]) } })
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

/// Runs the window's event loop until the releases page is idle and `done`.
fn wait_for(ui: &AppWindow, done: impl Fn(&GameReleasesState) -> bool) {
    wait_until(|| {
        let state = ui.global::<GameReleasesState>();
        !state.get_busy() && done(&state)
    });
}

fn wait_until(done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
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
    let server = Arc::new(Server::default());
    let api = ApiClient::with_transport("http://test", "/v1", server.clone());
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
        // Only a candidate's patch notes can be written. Approving saves them.
        assert_eq!(state.get_patching(), label == "Approve");
        if label == "Approve" {
            assert_eq!(state.get_patch_texts().row_data(0).unwrap().language, "en");
            state.invoke_patch_text("en".into(), "The first fruit.".into());
        }
        assert!(!state.get_can_open());
        state.invoke_act("".into(), "".into(), "".into());
        assert!(state.get_busy());
        wait_for(ui, |s| s.get_review_title() == title);
    }
    assert_eq!(state.get_action_label(), "", "nothing is left to do");
    state.invoke_cancel();
    let row = state.get_table_rows().row_data(0).unwrap();
    assert_eq!(row.cells.row_data(2).unwrap(), "Live");
    assert!(state.get_note().starts_with("There is no full backup yet."));
    assert_eq!(
        *server.notes.lock().unwrap(),
        json!({ "text": { "en": "The first fruit." }, "leave_out": [] })
    );

    // Opening the wiki lists what becomes public first.
    assert!(state.get_can_open());
    state.invoke_open_wiki();
    wait_for(ui, |s| s.get_review_title() == "Open the wiki");
    let listed = state.get_changes().row_data(0).unwrap();
    assert_eq!(
        (listed.title.as_str(), listed.details.as_str()),
        ("Fruits (1)", "Apple")
    );
    assert_eq!(state.get_confirm_version(), "0.1.0");
    state.invoke_act("".into(), "".into(), "".into());
    wait_for(ui, |s| !s.get_can_open());
    assert!(!state.get_review_open());

    // A running server is told to restart.
    state.invoke_show_servers();
    wait_for(ui, |s| s.get_review_title() == "Game servers");
    let line = state.get_changes().row_data(0).unwrap();
    assert_eq!(line.title, "Main (live) plays 0.1.0");
    assert!(state.get_line_action() == "Restart soon" && line.included);
    assert!(
        state
            .get_notes()
            .ends_with("0.1.0, registered on 23 December 2026 by Ada")
    );
    state.invoke_line_act(line.id);
    wait_for(ui, |s| !s.get_changes().row_data(0).unwrap().included);
    state.invoke_cancel();

    // Blocking one record, and lifting that.
    state.invoke_show_blocks();
    wait_for(ui, |s| s.get_review_title() == "Blocks");
    assert!(state.get_asks_key() && state.get_asks_reason());
    state.invoke_act("fruit.apple ".into(), "Too many".into(), "".into());
    wait_for(ui, |s| s.get_changes().row_count() == 1);
    let line = state.get_changes().row_data(0).unwrap();
    assert_eq!(
        (line.title.as_str(), line.details.as_str()),
        (
            "fruit.apple",
            "Too many\nBlocked on 24 December 2026 by Ada."
        )
    );
    assert_eq!(state.get_line_action(), "Lift");
    state.invoke_line_act(line.id);
    wait_for(ui, |s| s.get_changes().row_count() == 0);
    state.invoke_cancel();

    // Closing the game, and opening it again.
    assert!(state.get_can_close_game() && !state.get_can_open_game());
    state.invoke_close_game();
    assert!(state.get_asks_minutes() && !state.get_asks_reason());
    state.invoke_act("".into(), "".into(), "soon".into());
    assert_eq!(
        state.get_review_error(),
        "Give the minutes as a whole number."
    );
    state.invoke_act("".into(), "".into(), "5".into());
    wait_for(ui, |s| s.get_can_open_game());
    assert!(!state.get_review_open() && !state.get_can_close_game());
    assert!(state.get_note().starts_with("The game is closed."));
    state.invoke_open_game();
    wait_for(ui, |s| s.get_can_close_game());

    // Withdrawing a release shows who plays it, and asks why.
    state.invoke_open("1".into());
    wait_for(ui, |s| s.get_review_open());
    let more: Vec<_> = state.get_more().iter().collect();
    assert_eq!(more, ["Withdraw", "Block"]);
    state.invoke_act_more(0);
    wait_for(ui, |s| s.get_review_title() == "Withdraw 0.1.0");
    assert_eq!(
        state.get_summary(),
        "1 server plays it now, with 3 players."
    );
    state.invoke_act("".into(), "It breaks trees".into(), "15".into());
    wait_for(ui, |s| s.get_review_title() == "0.1.0 · Withdrawn");
    assert!(
        state
            .get_notes()
            .contains("24 December 2026: It breaks trees")
    );
    state.invoke_cancel();
    let sent = server.emergency.lock().unwrap().clone();
    let bodies = [
        json!({ "record": "fruit.apple", "reason": "Too many" }),
        json!({}),
        json!({ "release": null, "minutes": 5 }),
        json!({}),
        json!({ "minutes": 15, "reason": "It breaks trees" }),
    ];
    assert_eq!(sent.into_iter().map(|s| s.1).collect::<Vec<_>>(), bodies);

    // A player's suggestion is accepted with the record whose draft has the fix.
    ui.invoke_content_opened("/p/GAME/content/suggestions".into());
    let queue = ui.global::<GameSuggestionsState>();
    wait_until(|| !queue.get_busy() && queue.get_table_rows().row_count() == 1);
    assert_eq!(queue.get_statuses().row_data(0).unwrap().label, "New (1)");
    queue.invoke_open("s1".into());
    assert_eq!(queue.get_text(), "It is a pear.");
    assert!(queue.get_can_accept() && queue.get_can_decline() && queue.get_can_review());
    queue.invoke_accept(queue.get_draft_key());
    wait_until(|| !queue.get_busy() && queue.get_table_rows().row_count() == 0);
    assert!(!queue.get_dialog_open());
    assert_eq!(
        queue.get_statuses().row_data(2).unwrap().label,
        "Accepted (1)"
    );

    // A reported deck is removed, and its author stopped. It is then in the list of removed ones.
    ui.invoke_content_opened("/p/GAME/content/shared".into());
    let decks = ui.global::<GameSharedState>();
    wait_until(|| !decks.get_busy() && decks.get_table_rows().row_count() == 1);
    assert_eq!(decks.get_views().row_data(0).unwrap().label, "Reported (1)");
    decks.invoke_open("bcdf2345".into());
    assert_eq!(decks.get_reports(), "Spam or advertisement: Gold");
    assert!(decks.get_can_block() && decks.get_can_feature() && !decks.get_removed());
    decks.invoke_decide("remove".into(), "Spam".into(), true);
    wait_until(|| !decks.get_busy() && decks.get_table_rows().row_count() == 0);
    assert!(!decks.get_dialog_open());
    assert_eq!(
        *server.shared.lock().unwrap(),
        Some(json!({ "action": "remove", "reason": "Spam", "block": true }))
    );
    decks.invoke_look("removed".into(), "wo lf".into());
    wait_until(|| !decks.get_busy() && decks.get_table_rows().row_count() == 1);
    decks.invoke_open("bcdf2345".into());
    assert!(decks.get_removed() && !decks.get_can_feature());
}
