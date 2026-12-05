//! The audit log controller shared by Rimelight Space and Rimelight Personal: plain Rust with no Slint.
//!
//! The wire shape is the one both servers answer for `GET .../admin/audit`:
//! `{ "events": [ { id, at, actor: { id, name } | null, area, action, targetKind, targetId, scope | null, detail } ],
//! "next": "<at of the last event>" | null }`, newest first. Space (`/v1/admin/audit`) filters by area, action, actor and
//! scope. Personal (`/api/admin/audit`) filters by area and action only and ignores `actor` and `scope`, so an app on
//! Personal should not offer the actor field. This crate does not know which app it runs in: the app passes its path
//! and composes its filter fields.
//!
//! Paging is keyset: `load_more` asks for events strictly older than the last page's `next`.
//!
//! Threading follows `DriveController`: the transport may answer on another thread or inside `get`, the state lock is
//! never held across a transport call or an `on_change` call, and a page that arrives after the filter has changed is
//! ignored.
//!
//! The transport is its own small trait, so this crate does not depend on `drive_ui`. Paths are full paths from the
//! transport's origin, for example `/v1/admin/audit?area=drive-admin`.

use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};

/// The page's Slint markup, for an app's build script to register as the library path `audit_ui`.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// Events per page. The servers default to 50 and allow up to 200.
pub const PAGE_SIZE: usize = 50;

type Reply = Box<dyn FnOnce(Result<Value, AuditError>) + Send>;

/// The app's authenticated HTTP client for the audit route. `path` is a full path from the origin, with its query.
///
/// Each `reply` is called exactly once. It may be called before `get` returns.
pub trait AuditTransport: Send + Sync {
    fn get(&self, path: &str, reply: Reply);
}

/// A failed request. `status` is `None` when no response arrived or it did not parse. `code` is the server's `error`
/// field. `message` is the text to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditError {
    pub status: Option<u16>,
    pub code: Option<String>,
    pub message: String,
}

impl AuditError {
    pub fn new(status: Option<u16>, code: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.map(str::to_owned),
            message: message.into(),
        }
    }
}

fn malformed() -> AuditError {
    AuditError::new(None, None, "Unexpected reply from the server.")
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The filters the operator can set. Blank fields are not sent. `before` is a starting cursor (an ISO 8601 instant):
/// the first page is the events older than it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditFilter {
    pub area: String,
    pub action: String,
    pub actor: String,
    pub before: String,
}

/// Trims every field and checks the two that the server would refuse: `actor` must be a UUID and `before` an ISO 8601
/// date-time. Returns the trimmed filter, or the message to show.
pub fn check_filter(filter: &AuditFilter) -> Result<AuditFilter, String> {
    let clean = AuditFilter {
        area: filter.area.trim().to_owned(),
        action: filter.action.trim().to_owned(),
        actor: filter.actor.trim().to_owned(),
        before: filter.before.trim().to_owned(),
    };
    if !clean.actor.is_empty() && !is_uuid(&clean.actor) {
        return Err("actor is a user id (UUID).".to_owned());
    }
    if !clean.before.is_empty() && !is_instant(&clean.before) {
        return Err("before is an ISO 8601 date-time, such as 2026-12-01T00:00:00Z.".to_owned());
    }
    Ok(clean)
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// `dddd-dd-ddT...`, the shape the servers check before parsing.
fn is_instant(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 11
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && b[10] == b'T'
}

/// Percent-encodes a query value: unreserved characters stay, everything else becomes `%XX`.
pub fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The query string for one page, without the `?`. Order: area, action, actor, before, limit. A `cursor` (the last
/// page's `next`) is the `before` for a further page; otherwise the filter's `before` is used.
pub fn query_string(filter: &AuditFilter, cursor: Option<&str>, limit: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (key, value) in [
        ("area", filter.area.trim()),
        ("action", filter.action.trim()),
        ("actor", filter.actor.trim()),
    ] {
        if !value.is_empty() {
            parts.push(format!("{key}={}", encode(value)));
        }
    }
    let before = match cursor {
        Some(c) => Some(c.to_owned()),
        None => {
            let b = filter.before.trim();
            (!b.is_empty()).then(|| b.to_owned())
        }
    };
    if let Some(before) = before {
        parts.push(format!("before={}", encode(&before)));
    }
    parts.push(format!("limit={limit}"));
    parts.join("&")
}

// ---------------------------------------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------------------------------------

/// Who acted. Absent on a system action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditActor {
    pub id: String,
    /// Null on Personal, which does not look names up.
    pub name: Option<String>,
}

/// One audit event as the server sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEvent {
    pub id: String,
    /// ISO 8601 instant, UTC.
    pub at: String,
    pub actor: Option<AuditActor>,
    pub area: String,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    pub scope: Option<String>,
    pub detail: Value,
}

/// One page of events and the cursor for the next (`None` at the end of the log).
#[derive(Debug, Clone, PartialEq)]
pub struct AuditPage {
    pub events: Vec<AuditEvent>,
    pub next: Option<String>,
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn event_from(v: &Value) -> Option<AuditEvent> {
    let actor = match v.get("actor") {
        None | Some(Value::Null) => None,
        Some(a) => Some(AuditActor {
            id: str_field(a, "id")?,
            name: str_field(a, "name"),
        }),
    };
    Some(AuditEvent {
        id: str_field(v, "id")?,
        at: str_field(v, "at")?,
        actor,
        area: str_field(v, "area")?,
        action: str_field(v, "action")?,
        target_kind: str_field(v, "targetKind")?,
        target_id: str_field(v, "targetId")?,
        scope: str_field(v, "scope"),
        detail: v.get("detail").cloned().unwrap_or_else(|| json!({})),
    })
}

/// Reads one reply of the audit route.
pub fn parse_page(value: &Value) -> Result<AuditPage, AuditError> {
    let list = value
        .get("events")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    let events = list
        .iter()
        .map(event_from)
        .collect::<Option<Vec<AuditEvent>>>()
        .ok_or_else(malformed)?;
    let next = match value.get("next") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(malformed)?.to_owned()),
    };
    Ok(AuditPage { events, next })
}

/// One table row, as text. The app maps it onto its Slint row struct.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    pub id: String,
    pub at: String,
    /// The actor's name, else their id, else "System".
    pub actor: String,
    pub area: String,
    pub action: String,
    /// `target_kind: target_id`.
    pub target: String,
    /// Empty when the event has no scope.
    pub scope: String,
    /// The detail as indented JSON. Empty for an empty object, so the expanded row shows nothing.
    pub detail: String,
}

pub fn row_of(e: &AuditEvent) -> AuditRow {
    let actor = match &e.actor {
        None => "System".to_owned(),
        Some(a) => a
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| a.id.clone()),
    };
    let detail = match &e.detail {
        Value::Object(map) if map.is_empty() => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    AuditRow {
        id: e.id.clone(),
        at: e.at.clone(),
        actor,
        area: e.area.clone(),
        action: e.action.clone(),
        target: format!("{}: {}", e.target_kind, e.target_id),
        scope: e.scope.clone().unwrap_or_default(),
        detail,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Controller
// ---------------------------------------------------------------------------------------------------------------------

/// What the audit page shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditView {
    /// The filter the rows were loaded with (trimmed).
    pub filter: AuditFilter,
    /// Newest first.
    pub rows: Vec<AuditRow>,
    /// True when the server has older events to give.
    pub has_more: bool,
    pub loading: bool,
    pub error: String,
}

struct AuditState {
    filter: AuditFilter,
    events: Vec<AuditEvent>,
    /// The `next` of the last page: where `load_more` continues.
    cursor: Option<String>,
    has_more: bool,
    loading: bool,
    error: String,
    /// Bumped on every filter change or refresh. A page from an older generation is dropped.
    generation: u64,
}

/// The audit log page state. Clone it freely: every clone shares the same state.
#[derive(Clone)]
pub struct AuditController {
    transport: Arc<dyn AuditTransport>,
    path: String,
    on_change: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<AuditState>>,
}

impl AuditController {
    /// `path` is the audit route, such as `/v1/admin/audit` (Space) or `/api/admin/audit` (Personal). `on_change` runs
    /// after every state change, on whichever thread made it. The page starts empty: call [`AuditController::set_filter`]
    /// to load the first page.
    pub fn new(
        transport: Arc<dyn AuditTransport>,
        path: impl Into<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            transport,
            path: path.into().trim_end_matches('/').to_owned(),
            on_change,
            state: Arc::new(Mutex::new(AuditState {
                filter: AuditFilter::default(),
                events: Vec::new(),
                cursor: None,
                has_more: false,
                loading: false,
                error: String::new(),
                generation: 0,
            })),
        }
    }

    pub fn view(&self) -> AuditView {
        let s = lock(&self.state);
        AuditView {
            filter: s.filter.clone(),
            rows: s.events.iter().map(row_of).collect(),
            has_more: s.has_more,
            loading: s.loading,
            error: s.error.clone(),
        }
    }

    /// The filter in effect.
    pub fn filter(&self) -> AuditFilter {
        lock(&self.state).filter.clone()
    }

    /// Applies a filter and loads the first page, dropping the rows already shown. A malformed actor or before is
    /// refused without a request, and the error is set.
    pub fn set_filter(&self, filter: AuditFilter) {
        match check_filter(&filter) {
            Ok(clean) => {
                self.update(|s| s.filter = clean);
                self.request_page(false);
            }
            Err(message) => self.update(|s| s.error = message),
        }
    }

    /// Reloads the first page with the current filter.
    pub fn refresh(&self) {
        self.request_page(false);
    }

    /// Appends the next page of older events. Does nothing while a page is loading or when the log has no more.
    pub fn load_more(&self) {
        self.request_page(true);
    }

    // --- Plumbing ---------------------------------------------------------------------------------------------------

    /// Mutates the state, releases the lock, then notifies.
    fn update<R>(&self, f: impl FnOnce(&mut AuditState) -> R) -> R {
        let result = {
            let mut guard = lock(&self.state);
            f(&mut guard)
        };
        (self.on_change)();
        result
    }

    fn request_page(&self, append: bool) {
        let plan = self.update(|s| {
            if append && (s.loading || !s.has_more) {
                return None;
            }
            if !append {
                s.generation += 1;
                s.events.clear();
                s.cursor = None;
                s.has_more = false;
            }
            s.loading = true;
            s.error.clear();
            let cursor = if append { s.cursor.as_deref() } else { None };
            let query = query_string(&s.filter, cursor, PAGE_SIZE);
            Some((s.generation, query))
        });
        let Some((generation, query)) = plan else {
            return;
        };
        let path = format!("{}?{}", self.path, query);
        let ctl = self.clone();
        self.transport.get(
            &path,
            Box::new(move |res: Result<Value, AuditError>| {
                let parsed = res.and_then(|v| parse_page(&v));
                ctl.update(|s| {
                    if s.generation != generation {
                        return;
                    }
                    s.loading = false;
                    match parsed {
                        Ok(page) => {
                            s.has_more = page.next.is_some();
                            s.cursor = page.next;
                            s.events.extend(page.events);
                        }
                        Err(e) => s.error = e.message,
                    }
                });
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    type Answer = Result<Value, AuditError>;

    #[derive(Default)]
    struct Fake {
        /// Base path (no query) to answers. Each answer is used once, except the last, which repeats.
        rules: Mutex<Vec<(String, VecDeque<Answer>)>>,
        /// Every full path requested, in order.
        log: Mutex<Vec<String>>,
        hold: Mutex<bool>,
        held: Mutex<Vec<(Reply, Answer)>>,
    }

    impl Fake {
        fn pages(&self, base: &str, answers: Vec<Answer>) {
            self.rules
                .lock()
                .unwrap()
                .push((base.to_owned(), answers.into()));
        }

        fn respond(&self, path: &str) -> Answer {
            let base = path.split('?').next().unwrap_or(path);
            let mut rules = self.rules.lock().unwrap();
            for (rule_base, answers) in rules.iter_mut().rev() {
                if rule_base.as_str() == base && !answers.is_empty() {
                    return if answers.len() > 1 {
                        answers.pop_front().unwrap()
                    } else {
                        answers.front().cloned().unwrap()
                    };
                }
            }
            Err(AuditError::new(
                Some(404),
                None,
                format!("no rule for {path}"),
            ))
        }

        fn requested(&self) -> Vec<String> {
            self.log.lock().unwrap().clone()
        }

        fn release_held(&self) {
            let held = std::mem::take(&mut *self.held.lock().unwrap());
            for (reply, answer) in held.into_iter().rev() {
                reply(answer);
            }
        }
    }

    impl AuditTransport for Fake {
        fn get(&self, path: &str, reply: Reply) {
            self.log.lock().unwrap().push(path.to_owned());
            let answer = self.respond(path);
            let hold = *self.hold.lock().unwrap();
            if hold {
                self.held.lock().unwrap().push((reply, answer));
            } else {
                reply(answer);
            }
        }
    }

    fn noop() -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }

    const SPACE: &str = "/v1/admin/audit";
    const PERSONAL: &str = "/api/admin/audit";

    fn space_event(id: &str, at: &str) -> Value {
        json!({
            "id": id,
            "at": at,
            "actor": { "id": "11111111-2222-3333-4444-555555555555", "name": "Ada" },
            "area": "drive-admin",
            "action": "tag.create",
            "targetKind": "drive_tag",
            "targetId": "t-1",
            "scope": null,
            "detail": { "name": "Work" },
        })
    }

    fn personal_event(id: &str, at: &str) -> Value {
        json!({
            "id": id,
            "at": at,
            "actor": { "id": "11111111-2222-3333-4444-555555555555", "name": null },
            "area": "drive",
            "action": "tag.delete",
            "targetKind": "tag",
            "targetId": "t-2",
            "scope": null,
            "detail": {},
        })
    }

    fn page(events: Vec<Value>, next: Option<&str>) -> Answer {
        Ok(json!({ "events": events, "next": next }))
    }

    fn controller(f: &Arc<Fake>, path: &str) -> AuditController {
        let t: Arc<dyn AuditTransport> = f.clone();
        AuditController::new(t, path, noop())
    }

    #[test]
    fn parse_page_reads_space_and_personal_shapes() {
        let value = json!({
            "events": [space_event("e1", "2026-12-04T10:00:00.000Z"), personal_event("e2", "2026-12-03T09:00:00.000Z")],
            "next": null,
        });
        let parsed = parse_page(&value).unwrap();
        assert_eq!(parsed.events.len(), 2);
        assert_eq!(parsed.next, None);
        assert_eq!(
            parsed.events[0].actor.as_ref().unwrap().name.as_deref(),
            Some("Ada")
        );
        assert_eq!(parsed.events[1].actor.as_ref().unwrap().name, None);
        assert_eq!(parsed.events[0].target_kind, "drive_tag");
    }

    #[test]
    fn a_system_event_has_no_actor() {
        let value = json!({ "events": [{
            "id": "e3", "at": "2026-12-04T10:00:00Z", "actor": null, "area": "drive-admin",
            "action": "media.migrate", "targetKind": "drive", "targetId": "org:org", "scope": "org:org",
            "detail": { "moved": 2 },
        }], "next": "2026-12-04T10:00:00Z" });
        let parsed = parse_page(&value).unwrap();
        assert!(parsed.events[0].actor.is_none());
        assert_eq!(parsed.next.as_deref(), Some("2026-12-04T10:00:00Z"));
        assert_eq!(row_of(&parsed.events[0]).actor, "System");
        assert_eq!(row_of(&parsed.events[0]).scope, "org:org");
    }

    #[test]
    fn a_malformed_reply_is_an_error() {
        assert!(parse_page(&json!({ "nope": true })).is_err());
        assert!(parse_page(&json!({ "events": [{ "id": 3 }], "next": null })).is_err());
        assert!(parse_page(&json!({ "events": [], "next": 7 })).is_err());
    }

    #[test]
    fn query_skips_blanks_encodes_and_prefers_the_cursor_over_before() {
        let filter = AuditFilter {
            area: " drive admin ".to_owned(),
            action: String::new(),
            actor: "  ".to_owned(),
            before: "2026-01-01T00:00:00Z".to_owned(),
        };
        assert_eq!(
            query_string(&filter, None, 50),
            "area=drive%20admin&before=2026-01-01T00%3A00%3A00Z&limit=50"
        );
        assert_eq!(
            query_string(&filter, Some("2025-06-01T00:00:00.5Z"), 20),
            "area=drive%20admin&before=2025-06-01T00%3A00%3A00.5Z&limit=20"
        );
        assert_eq!(query_string(&AuditFilter::default(), None, 50), "limit=50");
    }

    #[test]
    fn check_filter_refuses_a_bad_actor_or_before() {
        let bad_actor = AuditFilter {
            actor: "ada".to_owned(),
            ..AuditFilter::default()
        };
        assert!(check_filter(&bad_actor).unwrap_err().contains("UUID"));

        let bad_before = AuditFilter {
            before: "yesterday".to_owned(),
            ..AuditFilter::default()
        };
        assert!(check_filter(&bad_before).unwrap_err().contains("ISO 8601"));

        let good = AuditFilter {
            actor: " 11111111-2222-3333-4444-555555555555 ".to_owned(),
            before: "2026-12-01T00:00:00Z".to_owned(),
            ..AuditFilter::default()
        };
        let clean = check_filter(&good).unwrap();
        assert_eq!(clean.actor, "11111111-2222-3333-4444-555555555555");
    }

    #[test]
    fn set_filter_loads_the_first_page_with_the_filter() {
        let f = Arc::new(Fake::default());
        f.pages(
            PERSONAL,
            vec![page(
                vec![personal_event("e2", "2026-12-03T09:00:00.000Z")],
                None,
            )],
        );
        let ctl = controller(&f, PERSONAL);
        ctl.set_filter(AuditFilter {
            area: "drive".to_owned(),
            ..AuditFilter::default()
        });
        assert_eq!(
            f.requested(),
            vec!["/api/admin/audit?area=drive&limit=50".to_owned()]
        );
        let view = ctl.view();
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].actor, "11111111-2222-3333-4444-555555555555");
        assert_eq!(view.rows[0].detail, "", "an empty detail shows nothing");
        assert!(!view.has_more);
        assert!(!view.loading);
        assert_eq!(view.filter.area, "drive");
    }

    #[test]
    fn load_more_pages_with_the_cursor_and_stops_at_the_end() {
        let f = Arc::new(Fake::default());
        let first = page(
            vec![
                space_event("e1", "2026-12-04T10:00:00.000Z"),
                space_event("e2", "2026-12-04T09:00:00.000Z"),
            ],
            Some("2026-12-04T09:00:00.000Z"),
        );
        let second = page(vec![space_event("e3", "2026-12-04T08:00:00.000Z")], None);
        f.pages(SPACE, vec![first, second]);
        let ctl = controller(&f, SPACE);

        ctl.set_filter(AuditFilter::default());
        assert_eq!(ctl.view().rows.len(), 2);
        assert!(ctl.view().has_more);

        ctl.load_more();
        let requested = f.requested();
        assert_eq!(requested.len(), 2);
        assert!(
            requested[1].contains("before=2026-12-04T09%3A00%3A00.000Z"),
            "{}",
            requested[1]
        );
        let view = ctl.view();
        assert_eq!(view.rows.len(), 3);
        assert_eq!(view.rows[2].id, "e3");
        assert!(!view.has_more);

        ctl.load_more();
        assert_eq!(
            f.requested().len(),
            2,
            "no request once the log is exhausted"
        );
    }

    #[test]
    fn load_more_does_nothing_while_a_page_is_loading() {
        let f = Arc::new(Fake::default());
        f.pages(
            SPACE,
            vec![page(
                vec![space_event("e1", "2026-12-04T10:00:00Z")],
                Some("2026-12-04T10:00:00Z"),
            )],
        );
        let ctl = controller(&f, SPACE);
        *f.hold.lock().unwrap() = true;
        ctl.set_filter(AuditFilter::default());
        assert!(ctl.view().loading);
        ctl.load_more();
        assert_eq!(f.requested().len(), 1);
        *f.hold.lock().unwrap() = false;
        f.release_held();
        assert!(!ctl.view().loading);
        assert_eq!(ctl.view().rows.len(), 1);
    }

    #[test]
    fn a_page_for_a_filter_left_behind_is_dropped() {
        let f = Arc::new(Fake::default());
        f.pages(
            SPACE,
            vec![
                page(vec![space_event("from-a", "2026-12-04T10:00:00Z")], None),
                page(vec![space_event("from-b", "2026-12-04T11:00:00Z")], None),
            ],
        );
        let ctl = controller(&f, SPACE);
        *f.hold.lock().unwrap() = true;
        ctl.set_filter(AuditFilter {
            area: "drive".to_owned(),
            ..AuditFilter::default()
        });
        ctl.set_filter(AuditFilter {
            area: "drive-admin".to_owned(),
            ..AuditFilter::default()
        });
        // The reply for the second filter lands first; the first filter's reply is older and must not win.
        f.release_held();
        let view = ctl.view();
        assert_eq!(view.filter.area, "drive-admin");
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].id, "from-b");
    }

    #[test]
    fn a_failed_next_page_keeps_the_rows_already_shown() {
        let f = Arc::new(Fake::default());
        f.pages(
            SPACE,
            vec![
                page(
                    vec![space_event("e1", "2026-12-04T10:00:00Z")],
                    Some("2026-12-04T10:00:00Z"),
                ),
                Err(AuditError::new(
                    Some(500),
                    Some("server_error"),
                    "Something went wrong.",
                )),
            ],
        );
        let ctl = controller(&f, SPACE);
        ctl.set_filter(AuditFilter::default());
        ctl.load_more();
        let view = ctl.view();
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.error, "Something went wrong.");
        assert!(view.has_more, "the cursor is kept so a retry can continue");
    }

    #[test]
    fn a_malformed_actor_is_refused_without_a_request() {
        let f = Arc::new(Fake::default());
        let ctl = controller(&f, SPACE);
        ctl.set_filter(AuditFilter {
            actor: "not-a-uuid".to_owned(),
            ..AuditFilter::default()
        });
        assert!(ctl.view().error.contains("UUID"));
        assert!(f.requested().is_empty());
    }

    #[test]
    fn row_falls_back_to_the_actor_id_when_there_is_no_name() {
        let parsed = parse_page(
            &json!({ "events": [personal_event("e2", "2026-12-03T09:00:00Z")], "next": null }),
        )
        .unwrap();
        let row = row_of(&parsed.events[0]);
        assert_eq!(row.actor, "11111111-2222-3333-4444-555555555555");
        assert_eq!(row.target, "tag: t-2");
    }

    #[test]
    fn a_non_empty_detail_is_pretty_printed() {
        let parsed = parse_page(
            &json!({ "events": [space_event("e1", "2026-12-04T10:00:00Z")], "next": null }),
        )
        .unwrap();
        let row = row_of(&parsed.events[0]);
        assert!(row.detail.contains("\"name\": \"Work\""), "{}", row.detail);
        assert!(row.detail.contains('\n'));
    }
}
