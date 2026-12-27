//! The audit log controller shared by Rimelight Space and Rimelight Personal: plain Rust with no Slint.
//!
//! Both servers answer the same routes under the app's admin path (`/v1/admin/audit` on Space, `/api/admin/audit` on
//! Personal): the log (`GET .../audit`), its export, the chain check, the stats, the alerts, the settings and the purge.
//! Every filter is sent as it is: area, action, actor, scope, target kind and id, the text search, and the `after` (inclusive)
//! and `before` (exclusive) date range. The log pages by the server's opaque cursor (`cursor=<next>`), not by a date.
//!
//! This crate does not know which app it runs in. The app passes its path, implements [`AuditTransport`] over its signed
//! client, and draws the parts in `ui/audit.slint` from the [`AuditView`] the controller gives it.
//!
//! Threading follows `DriveController`: the transport may answer on another thread or inside `get`, the state lock is
//! never held across a transport call or an `on_change` call, and a page or reply that arrives after its request was
//! superseded is ignored. The live refresh runs on a thread on native targets; on the web the app calls
//! [`AuditController::live_tick`] from its own timer.
//!
//! The transport is its own small trait, so this crate does not depend on `drive_ui`. Paths are full paths from the
//! transport's origin, for example `/v1/admin/audit?area=drive-admin`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Map, Value, json};

/// The page's Slint markup, for an app's build script to register as the library path `audit_ui`.
pub const UI_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");

/// The alert rule form's text fields, as typed. A blank `id` adds a rule; a set one edits it.
#[derive(Debug, Clone, Copy)]
pub struct AlertRuleForm<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub area: &'a str,
    pub action: &'a str,
    pub actor: &'a str,
    pub count: &'a str,
    pub window_minutes: &'a str,
}

/// Events per page. The servers default to 50 and allow up to 200.
pub const PAGE_SIZE: usize = 50;

/// How often the live log reloads its first page.
pub const LIVE_INTERVAL: Duration = Duration::from_secs(15);

/// Consecutive events with the same actor and action, each at most this far from the group's first, are drawn as one row.
pub const GROUP_WINDOW_MS: i64 = 60_000;

/// A reply carrying JSON.
pub type JsonReply = Box<dyn FnOnce(Result<Value, AuditError>) + Send>;

/// A reply carrying file bytes (an export).
pub type BytesReply = Box<dyn FnOnce(Result<Vec<u8>, AuditError>) + Send>;

/// The app's authenticated HTTP client for the audit route. `path` is a full path from the origin, with its query.
///
/// Each `reply` is called exactly once. It may be called before the method returns.
pub trait AuditTransport: Send + Sync {
    /// A GET that answers JSON.
    fn get(&self, path: &str, reply: JsonReply);
    /// A GET that answers file bytes, for an export.
    fn get_bytes(&self, path: &str, reply: BytesReply);
    /// A PUT with a JSON body.
    fn put(&self, path: &str, body: Value, reply: JsonReply);
    /// A POST with a JSON body.
    fn post(&self, path: &str, body: Value, reply: JsonReply);
}

/// The app's saved filters, kept in its own local settings. The controller hands over the whole list on every save.
pub trait SavedFilters: Send + Sync {
    /// The list as last saved. Empty when nothing was saved.
    fn load(&self) -> Vec<(String, AuditFilter)>;
    /// Replaces the stored list.
    fn save(&self, filters: &[(String, AuditFilter)]);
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

// ---------------------------------------------------------------------------------------------------------------------
// Filters and query strings
// ---------------------------------------------------------------------------------------------------------------------

/// The filters the operator can set. Blank fields are not sent. `after` is inclusive and `before` exclusive: together
/// they are a date range (ISO 8601 instants). Neither is the paging cursor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditFilter {
    pub area: String,
    pub action: String,
    /// A user id (UUID).
    pub actor: String,
    pub scope: String,
    pub target_kind: String,
    pub target_id: String,
    /// The text search.
    pub q: String,
    pub after: String,
    pub before: String,
}

/// The filter's fields as the servers name them, trimmed, in the order of the query string.
fn filter_pairs(f: &AuditFilter) -> [(&'static str, &str); 9] {
    [
        ("area", f.area.trim()),
        ("action", f.action.trim()),
        ("actor", f.actor.trim()),
        ("scope", f.scope.trim()),
        ("targetKind", f.target_kind.trim()),
        ("targetId", f.target_id.trim()),
        ("q", f.q.trim()),
        ("after", f.after.trim()),
        ("before", f.before.trim()),
    ]
}

/// Trims every field and checks the two that the server would refuse: `actor` must be a UUID, and `after` and `before`
/// must be ISO 8601 date-times. Returns the trimmed filter, or the message to show.
pub fn check_filter(filter: &AuditFilter) -> Result<AuditFilter, String> {
    let mut clean = filter.clone();
    for field in [
        &mut clean.area,
        &mut clean.action,
        &mut clean.actor,
        &mut clean.scope,
        &mut clean.target_kind,
        &mut clean.target_id,
        &mut clean.q,
        &mut clean.after,
        &mut clean.before,
    ] {
        let trimmed = field.trim().to_owned();
        *field = trimmed;
    }
    if !clean.actor.is_empty() && !is_uuid(&clean.actor) {
        return Err("actor is a user id (UUID).".to_owned());
    }
    for (name, value) in [("after", &clean.after), ("before", &clean.before)] {
        if !value.is_empty() && !is_instant(value) {
            return Err(format!(
                "{name} is an ISO 8601 date-time, such as 2026-12-01T00:00:00Z."
            ));
        }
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

/// The non-blank filter fields as `key=value` parts, in the servers' order.
fn filter_query_parts(filter: &AuditFilter) -> Vec<String> {
    filter_pairs(filter)
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| format!("{key}={}", encode(value)))
        .collect()
}

/// The query string for one page of the log, without the `?`: the filter, then `cursor` (the last page's `next`, when
/// there is one), then `limit`.
pub fn query_string(filter: &AuditFilter, cursor: Option<&str>, limit: usize) -> String {
    let mut parts = filter_query_parts(filter);
    if let Some(cursor) = cursor.map(str::trim).filter(|c| !c.is_empty()) {
        parts.push(format!("cursor={}", encode(cursor)));
    }
    parts.push(format!("limit={limit}"));
    parts.join("&")
}

/// The query string for an export: the format, then the filter. The servers export every matching event.
pub fn export_query(format: ExportFormat, filter: &AuditFilter) -> String {
    let mut parts = vec![format!("format={}", format.key())];
    parts.extend(filter_query_parts(filter));
    parts.join("&")
}

/// The query string for one page of the alerts: the cursor, then the limit.
fn alerts_query(cursor: Option<&str>, limit: usize) -> String {
    let mut parts = Vec::new();
    if let Some(cursor) = cursor {
        parts.push(format!("cursor={}", encode(cursor)));
    }
    parts.push(format!("limit={limit}"));
    parts.join("&")
}

// ---------------------------------------------------------------------------------------------------------------------
// Timestamps
// ---------------------------------------------------------------------------------------------------------------------

/// Milliseconds since the Unix epoch for a UTC ISO 8601 instant (`2026-12-04T10:00:00.000Z`). `None` for any other shape.
fn instant_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 {
        return None;
    }
    let num = |range: std::ops::Range<usize>| s.get(range)?.parse::<i64>().ok();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &s[19..];
    let mut millis = 0;
    if let Some(fraction) = rest.strip_prefix('.') {
        let digits: String = fraction.chars().take_while(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return None;
        }
        let kept = digits.len().min(3);
        millis = digits[..kept].parse::<i64>().ok()? * 10i64.pow(3 - kept as u32);
        rest = &fraction[digits.len()..];
    }
    if rest != "Z" {
        return None;
    }
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1_000 + millis)
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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
    /// The event's position in the hash chain.
    pub seq: u64,
    /// ISO 8601 instant, UTC.
    pub at: String,
    pub actor: Option<AuditActor>,
    pub area: String,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    pub scope: Option<String>,
    pub detail: Value,
    pub ip: Option<String>,
    pub user_agent: Option<String>,
    pub request_id: Option<String>,
    /// Empty for a row from before the hash chain, which the servers send as null.
    pub prev_hash: String,
    /// Empty for a row from before the hash chain, which the servers send as null.
    pub hash: String,
}

/// One page of events and the cursor for the next (`None` at the end of the list).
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
        seq: v.get("seq").and_then(Value::as_u64)?,
        at: str_field(v, "at")?,
        actor,
        area: str_field(v, "area")?,
        action: str_field(v, "action")?,
        target_kind: str_field(v, "targetKind")?,
        target_id: str_field(v, "targetId")?,
        scope: str_field(v, "scope"),
        detail: v.get("detail").cloned().unwrap_or_else(|| json!({})),
        ip: str_field(v, "ip"),
        user_agent: str_field(v, "userAgent"),
        request_id: str_field(v, "requestId"),
        prev_hash: str_field(v, "prevHash").unwrap_or_default(),
        hash: str_field(v, "hash").unwrap_or_default(),
    })
}

/// Reads one reply of the log or the alerts (the same shape).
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

/// The field-level changes in a detail that has `before` and `after` objects, as `field: old → new` lines. A field that is
/// missing on one side reads as null. Changes that are not objects read as one `old → new` line. No lines when nothing
/// changed or the detail has no before and after.
pub fn diff_lines(detail: &Value) -> Vec<String> {
    let (Some(before), Some(after)) = (detail.get("before"), detail.get("after")) else {
        return Vec::new();
    };
    match (before, after) {
        (Value::Object(old), Value::Object(new)) => {
            let null = Value::Null;
            let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
            keys.into_iter()
                .filter_map(|key| {
                    let was = old.get(key).unwrap_or(&null);
                    let now = new.get(key).unwrap_or(&null);
                    (was != now).then(|| format!("{key}: {} → {}", show(was), show(now)))
                })
                .collect()
        }
        _ if before != after => vec![format!("{} → {}", show(before), show(after))],
        _ => Vec::new(),
    }
}

/// A value as a diff shows it: a string bare, anything else as compact JSON.
fn show(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------------------------------

/// One table row, as text. The app maps it onto its Slint row struct. A row is one event, or a group of consecutive
/// events with the same actor and action (`count` is then more than one, and `children` are the events in the group).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRow {
    /// The event's id. For a group, the newest event's.
    pub id: String,
    pub at: String,
    /// The actor's name, else their id, else "System".
    pub actor: String,
    pub area: String,
    pub action: String,
    pub target_kind: String,
    pub target_id: String,
    /// `target_kind: target_id`.
    pub target: String,
    /// Empty when the event has no scope.
    pub scope: String,
    /// The detail as indented JSON. Empty for an empty object, so the expanded row shows nothing.
    pub detail: String,
    /// The before and after changes, one per line (see [`diff_lines`]). Empty when there are none.
    pub diff: String,
    pub ip: String,
    pub user_agent: String,
    pub request_id: String,
    /// The first twelve characters of the event's hash.
    pub hash: String,
    /// How many events the row stands for: one for an event, more for a group.
    pub count: usize,
    /// The events of a group, newest first. Empty for a single event.
    pub children: Vec<AuditRow>,
}

/// The row of one event.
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
        target_kind: e.target_kind.clone(),
        target_id: e.target_id.clone(),
        target: format!("{}: {}", e.target_kind, e.target_id),
        scope: e.scope.clone().unwrap_or_default(),
        detail,
        diff: diff_lines(&e.detail).join("\n"),
        ip: e.ip.clone().unwrap_or_default(),
        user_agent: e.user_agent.clone().unwrap_or_default(),
        request_id: e.request_id.clone().unwrap_or_default(),
        hash: e.hash.chars().take(12).collect(),
        count: 1,
        children: Vec::new(),
    }
}

/// The rows of a newest-first list: consecutive events with the same actor and action, each within
/// [`GROUP_WINDOW_MS`] of the group's first event (not of its neighbour), become one row.
pub fn group_rows(events: &[AuditEvent]) -> Vec<AuditRow> {
    let mut rows = Vec::new();
    let mut run: Vec<&AuditEvent> = Vec::new();
    for event in events {
        let joins = run.first().is_some_and(|first| joins_run(first, event));
        if !joins && !run.is_empty() {
            rows.push(run_row(&run));
            run.clear();
        }
        run.push(event);
    }
    if !run.is_empty() {
        rows.push(run_row(&run));
    }
    rows
}

/// Whether `next` belongs in the run that `first` opened: same actor, same action, and within the window of `first`.
fn joins_run(first: &AuditEvent, next: &AuditEvent) -> bool {
    let same_actor =
        first.actor.as_ref().map(|a| a.id.as_str()) == next.actor.as_ref().map(|a| a.id.as_str());
    let close = match (instant_ms(&first.at), instant_ms(&next.at)) {
        (Some(a), Some(b)) => (a - b).abs() <= GROUP_WINDOW_MS,
        _ => false,
    };
    same_actor && first.action == next.action && close
}

fn run_row(run: &[&AuditEvent]) -> AuditRow {
    if run.len() == 1 {
        return row_of(run[0]);
    }
    let first = row_of(run[0]);
    let children: Vec<AuditRow> = run.iter().map(|e| row_of(e)).collect();
    AuditRow {
        count: children.len(),
        children,
        detail: String::new(),
        diff: String::new(),
        ..first
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Export, verify, stats
// ---------------------------------------------------------------------------------------------------------------------

/// A file format the server exports the log as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Jsonl,
    Xlsx,
    Pdf,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 4] = [
        ExportFormat::Csv,
        ExportFormat::Jsonl,
        ExportFormat::Xlsx,
        ExportFormat::Pdf,
    ];

    /// The name the server takes (`format=csv`), and the file extension.
    pub fn key(self) -> &'static str {
        match self {
            ExportFormat::Csv => "csv",
            ExportFormat::Jsonl => "jsonl",
            ExportFormat::Xlsx => "xlsx",
            ExportFormat::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::Csv => "CSV",
            ExportFormat::Jsonl => "JSON lines",
            ExportFormat::Xlsx => "Excel",
            ExportFormat::Pdf => "PDF",
        }
    }

    pub fn from_key(key: &str) -> Option<ExportFormat> {
        ExportFormat::ALL.into_iter().find(|f| f.key() == key)
    }
}

/// The result of the chain check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    pub ok: bool,
    pub checked: u64,
    /// The first event whose hash does not follow from the one before, when the chain is broken.
    pub first_bad_seq: Option<u64>,
}

pub fn parse_verify(v: &Value) -> Result<VerifyReport, AuditError> {
    Ok(VerifyReport {
        ok: v.get("ok").and_then(Value::as_bool).ok_or_else(malformed)?,
        checked: v
            .get("checked")
            .and_then(Value::as_u64)
            .ok_or_else(malformed)?,
        first_bad_seq: match v.get("firstBadSeq") {
            None | Some(Value::Null) => None,
            Some(n) => Some(n.as_u64().ok_or_else(malformed)?),
        },
    })
}

/// One bar of the stats: a key, the label to show (an actor's name, else the key), and the count.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatBucket {
    pub key: String,
    pub label: String,
    pub count: u64,
}

/// The counts behind the stats panel, for the filter in effect.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditStats {
    pub by_area: Vec<StatBucket>,
    pub by_actor: Vec<StatBucket>,
    pub by_day: Vec<StatBucket>,
}

fn bucket_list(
    v: &Value,
    list: &str,
    key: &str,
    name: Option<&str>,
) -> Result<Vec<StatBucket>, AuditError> {
    v.get(list)
        .and_then(Value::as_array)
        .ok_or_else(malformed)?
        .iter()
        .map(|item| -> Result<StatBucket, AuditError> {
            let k = str_field(item, key).ok_or_else(malformed)?;
            let label = name
                .and_then(|n| str_field(item, n))
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| k.clone());
            let count = item
                .get("count")
                .and_then(Value::as_u64)
                .ok_or_else(malformed)?;
            Ok(StatBucket {
                key: k,
                label,
                count,
            })
        })
        .collect()
}

pub fn parse_stats(v: &Value) -> Result<AuditStats, AuditError> {
    Ok(AuditStats {
        by_area: bucket_list(v, "byArea", "key", None)?,
        by_actor: bucket_list(v, "byActor", "key", Some("name"))?,
        by_day: bucket_list(v, "byDay", "day", None)?,
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------------------------------

/// An alert rule. A blank `area`, `action` or `actor` matches any.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AlertRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub area: String,
    pub action: String,
    pub actor: String,
    pub threshold_count: u32,
    pub window_minutes: u32,
}

/// A scheduled export: its format and cadence, the filter it exports, and the drive and folder it is saved to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Schedule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// An [`ExportFormat::key`].
    pub format: String,
    /// `daily`, `weekly` or `monthly`.
    pub cadence: String,
    pub filter: AuditFilter,
    pub drive_id: String,
    pub folder_id: Option<String>,
    pub last_run_at: Option<String>,
}

/// The audit settings. `retention` maps an area (or `*` for every area) to its days, where `None` keeps forever.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditSettings {
    pub retention: BTreeMap<String, Option<u32>>,
    pub log_reads: bool,
    pub alert_rules: Vec<AlertRule>,
    pub schedules: Vec<Schedule>,
}

fn alert_rule_from(v: &Value) -> Option<AlertRule> {
    let threshold = v.get("threshold")?;
    Some(AlertRule {
        id: str_field(v, "id")?,
        name: str_field(v, "name")?,
        enabled: v.get("enabled")?.as_bool()?,
        area: str_field(v, "area").unwrap_or_default(),
        action: str_field(v, "action").unwrap_or_default(),
        actor: str_field(v, "actor").unwrap_or_default(),
        threshold_count: u32::try_from(threshold.get("count")?.as_u64()?).ok()?,
        window_minutes: u32::try_from(threshold.get("windowMinutes")?.as_u64()?).ok()?,
    })
}

fn schedule_from(v: &Value) -> Option<Schedule> {
    Some(Schedule {
        id: str_field(v, "id")?,
        name: str_field(v, "name")?,
        enabled: v.get("enabled")?.as_bool()?,
        format: str_field(v, "format")?,
        cadence: str_field(v, "cadence")?,
        filter: filter_from_json(v.get("filter")?),
        drive_id: str_field(v, "driveId")?,
        folder_id: str_field(v, "folderId"),
        last_run_at: str_field(v, "lastRunAt"),
    })
}

/// Reads the settings reply (or the body of a PUT that echoes them).
pub fn parse_settings(v: &Value) -> Result<AuditSettings, AuditError> {
    let retention = match v.get("retention") {
        Some(Value::Object(map)) => {
            let mut out = BTreeMap::new();
            for (area, days) in map {
                let days = match days {
                    Value::Null => None,
                    other => Some(
                        u32::try_from(other.as_u64().ok_or_else(malformed)?)
                            .map_err(|_| malformed())?,
                    ),
                };
                out.insert(area.clone(), days);
            }
            out
        }
        _ => return Err(malformed()),
    };
    let alert_rules = v
        .get("alertRules")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?
        .iter()
        .map(alert_rule_from)
        .collect::<Option<Vec<AlertRule>>>()
        .ok_or_else(malformed)?;
    let schedules = v
        .get("schedules")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?
        .iter()
        .map(schedule_from)
        .collect::<Option<Vec<Schedule>>>()
        .ok_or_else(malformed)?;
    Ok(AuditSettings {
        retention,
        log_reads: v
            .get("logReads")
            .and_then(Value::as_bool)
            .ok_or_else(malformed)?,
        alert_rules,
        schedules,
    })
}

fn rule_json(r: &AlertRule) -> Value {
    let mut o = Map::new();
    o.insert("id".to_owned(), json!(r.id));
    o.insert("name".to_owned(), json!(r.name));
    o.insert("enabled".to_owned(), json!(r.enabled));
    for (key, value) in [
        ("area", &r.area),
        ("action", &r.action),
        ("actor", &r.actor),
    ] {
        if !value.is_empty() {
            o.insert(key.to_owned(), json!(value));
        }
    }
    o.insert(
        "threshold".to_owned(),
        json!({ "count": r.threshold_count, "windowMinutes": r.window_minutes }),
    );
    Value::Object(o)
}

fn schedule_json(s: &Schedule) -> Value {
    json!({
        "id": s.id,
        "name": s.name,
        "enabled": s.enabled,
        "format": s.format,
        "cadence": s.cadence,
        "filter": filter_to_json(&s.filter),
        "driveId": s.drive_id,
        "folderId": s.folder_id,
        "lastRunAt": s.last_run_at,
    })
}

/// The body the settings PUT takes: the whole settings object.
pub fn settings_to_json(s: &AuditSettings) -> Value {
    let mut retention = Map::new();
    for (area, days) in &s.retention {
        let value = match days {
            Some(d) => json!(d),
            None => Value::Null,
        };
        retention.insert(area.clone(), value);
    }
    json!({
        "retention": Value::Object(retention),
        "logReads": s.log_reads,
        "alertRules": s.alert_rules.iter().map(rule_json).collect::<Vec<Value>>(),
        "schedules": s.schedules.iter().map(schedule_json).collect::<Vec<Value>>(),
    })
}

/// The filter as the JSON the servers keep for a schedule and the app keeps for a saved filter. Blank fields are left out.
pub fn filter_to_json(f: &AuditFilter) -> Value {
    let map: Map<String, Value> = filter_pairs(f)
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| (key.to_owned(), json!(value)))
        .collect();
    Value::Object(map)
}

/// The filter from its JSON. Missing fields are blank.
pub fn filter_from_json(v: &Value) -> AuditFilter {
    let text = |key: &str| str_field(v, key).unwrap_or_default();
    AuditFilter {
        area: text("area"),
        action: text("action"),
        actor: text("actor"),
        scope: text("scope"),
        target_kind: text("targetKind"),
        target_id: text("targetId"),
        q: text("q"),
        after: text("after"),
        before: text("before"),
    }
}

/// The saved filters as the app stores them: a JSON array of `{ name, filter }`.
pub fn saved_to_json(list: &[(String, AuditFilter)]) -> Value {
    Value::Array(
        list.iter()
            .map(|(name, filter)| json!({ "name": name, "filter": filter_to_json(filter) }))
            .collect(),
    )
}

/// The saved filters from their stored JSON. Items without a name or a filter are skipped.
pub fn saved_from_json(value: &Value) -> Vec<(String, AuditFilter)> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let name = str_field(item, "name")?;
                    let filter = item.get("filter")?;
                    Some((name, filter_from_json(filter)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A positive whole number from a text field, or `None`.
fn parse_positive(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok().filter(|n| *n > 0)
}

/// A retention field: blank keeps forever, a number is the days. `Err` carries the message to show.
pub fn parse_retention_days(text: &str) -> Result<Option<u32>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    parse_positive(text)
        .map(Some)
        .ok_or_else(|| "Retention is a number of days, or blank to keep forever.".to_owned())
}

/// The `at` of the newest event, as the server sent it.
fn newest_at(events: &[AuditEvent]) -> Option<String> {
    events
        .iter()
        .max_by_key(|e| instant_ms(&e.at))
        .map(|e| e.at.clone())
}

/// The first id of the form `prefix-N` that no existing item uses.
fn fresh_id(prefix: &str, taken: impl Iterator<Item = String>) -> String {
    let taken: BTreeSet<String> = taken.collect();
    (1u32..)
        .map(|n| format!("{prefix}-{n}"))
        .find(|id| !taken.contains(id))
        .unwrap_or_default()
}

/// Replaces the item that `same` matches, or appends it.
fn upsert<T>(items: &mut Vec<T>, same: impl Fn(&T) -> bool, item: T) {
    let existing = items.iter().position(same);
    match existing {
        Some(i) => items[i] = item,
        None => items.push(item),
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
    /// The log, newest first, grouped (see [`group_rows`]).
    pub rows: Vec<AuditRow>,
    /// True when the server has older events to give.
    pub has_more: bool,
    pub loading: bool,
    /// The error of the log.
    pub error: String,
    /// The saved filters, in the order they were saved.
    pub saved: Vec<(String, AuditFilter)>,
    /// True while the log reloads itself.
    pub live: bool,
    pub verify: Option<VerifyReport>,
    pub verifying: bool,
    pub stats: Option<AuditStats>,
    pub stats_loading: bool,
    /// The alerts, newest first, one row per alert event.
    pub alerts: Vec<AuditRow>,
    pub alerts_has_more: bool,
    pub alerts_loading: bool,
    pub alerts_error: String,
    pub settings: Option<AuditSettings>,
    pub settings_loading: bool,
    /// The result or the error of the last action that is not a load: an export, a purge, a saved filter, a setting.
    pub notice: String,
}

/// One paged list: the log or the alerts. `generation` is bumped on each fresh load, so a page from an older load is dropped.
#[derive(Default)]
struct Pages {
    events: Vec<AuditEvent>,
    /// The `next` of the last page: where `load_more` continues. `None` at the end of the list.
    cursor: Option<String>,
    loading: bool,
    error: String,
    generation: u64,
}

/// Which paged list a request is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Feed {
    Log,
    Alerts,
}

impl Feed {
    fn pages(self, s: &mut AuditState) -> &mut Pages {
        match self {
            Feed::Log => &mut s.log,
            Feed::Alerts => &mut s.alerts,
        }
    }
}

/// One single-value read (the stats, the chain check, the settings). The last reply is kept until the next one replaces it.
struct Slot<T> {
    value: Option<T>,
    busy: bool,
    generation: u64,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            value: None,
            busy: false,
            generation: 0,
        }
    }
}

#[derive(Default)]
struct AuditState {
    filter: AuditFilter,
    log: Pages,
    alerts: Pages,
    saved: Vec<(String, AuditFilter)>,
    live: bool,
    /// True while a live refresh's request is in flight.
    live_busy: bool,
    /// Bumped on each start and stop of the live refresh. A live thread stops when its token is no longer current.
    live_token: u64,
    verify: Slot<VerifyReport>,
    stats: Slot<AuditStats>,
    settings: Slot<AuditSettings>,
    notice: String,
}

/// The audit log page state. Clone it freely: every clone shares the same state.
#[derive(Clone)]
pub struct AuditController {
    transport: Arc<dyn AuditTransport>,
    path: String,
    on_change: Arc<dyn Fn() + Send + Sync>,
    store: Option<Arc<dyn SavedFilters>>,
    state: Arc<Mutex<AuditState>>,
}

impl AuditController {
    /// `path` is the audit route, such as `/v1/admin/audit` (Space) or `/api/admin/audit` (Personal). `on_change` runs
    /// after every state change, on whichever thread made it. The page starts empty: call [`AuditController::set_filter`]
    /// or [`AuditController::refresh`] to load the first page.
    pub fn new(
        transport: Arc<dyn AuditTransport>,
        path: impl Into<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            transport,
            path: path.into().trim_end_matches('/').to_owned(),
            on_change,
            store: None,
            state: Arc::new(Mutex::new(AuditState::default())),
        }
    }

    /// Connects the app's saved-filter storage and loads the saved list from it. Call it once, before the controller is
    /// shared.
    pub fn with_saved_filters(mut self, store: Arc<dyn SavedFilters>) -> Self {
        let saved = store.load();
        lock(&self.state).saved = saved;
        self.store = Some(store);
        self
    }

    pub fn view(&self) -> AuditView {
        let s = lock(&self.state);
        AuditView {
            filter: s.filter.clone(),
            rows: group_rows(&s.log.events),
            has_more: s.log.cursor.is_some(),
            loading: s.log.loading,
            error: s.log.error.clone(),
            saved: s.saved.clone(),
            live: s.live,
            verify: s.verify.value.clone(),
            verifying: s.verify.busy,
            stats: s.stats.value.clone(),
            stats_loading: s.stats.busy,
            alerts: s.alerts.events.iter().map(row_of).collect(),
            alerts_has_more: s.alerts.cursor.is_some(),
            alerts_loading: s.alerts.loading,
            alerts_error: s.alerts.error.clone(),
            settings: s.settings.value.clone(),
            settings_loading: s.settings.busy,
            notice: s.notice.clone(),
        }
    }

    /// The filter in effect.
    pub fn filter(&self) -> AuditFilter {
        lock(&self.state).filter.clone()
    }

    /// Applies a filter and loads the first page, dropping the rows already shown. A malformed actor, after or before is
    /// refused without a request, and the error is set.
    pub fn set_filter(&self, filter: AuditFilter) {
        match check_filter(&filter) {
            Ok(clean) => {
                self.update(|s| s.filter = clean);
                self.request_feed(Feed::Log, false);
            }
            Err(message) => self.update(|s| s.log.error = message),
        }
    }

    /// Filters the log to one target (a drive file, for example) and loads it. The history of a single object.
    pub fn for_target(&self, kind: &str, id: &str) {
        self.set_filter(AuditFilter {
            target_kind: kind.to_owned(),
            target_id: id.to_owned(),
            ..AuditFilter::default()
        });
    }

    /// Reloads the first page with the current filter.
    pub fn refresh(&self) {
        self.request_feed(Feed::Log, false);
    }

    /// Appends the next page of older events. Does nothing while a page is loading or when the log has no more.
    pub fn load_more(&self) {
        self.request_feed(Feed::Log, true);
    }

    // --- Alerts -----------------------------------------------------------------------------------------------------

    /// Reloads the alerts from the newest.
    pub fn load_alerts(&self) {
        self.request_feed(Feed::Alerts, false);
    }

    /// Appends the next page of older alerts.
    pub fn load_more_alerts(&self) {
        self.request_feed(Feed::Alerts, true);
    }

    // --- Export, verify, stats ----------------------------------------------------------------------------------------

    /// Exports every event that matches the current filter. `done` gets the file's bytes; the app saves them.
    pub fn export(
        &self,
        format: ExportFormat,
        done: impl FnOnce(Result<Vec<u8>, AuditError>) + Send + 'static,
    ) {
        let path = format!(
            "{}/export?{}",
            self.path,
            export_query(format, &self.filter())
        );
        self.transport.get_bytes(&path, Box::new(done));
    }

    /// Checks the hash chain. The result is in the view.
    pub fn verify(&self) {
        let path = format!("{}/verify", self.path);
        self.fetch(|s| &mut s.verify, path, parse_verify);
    }

    /// The counts by area, actor and day for the current filter.
    pub fn stats(&self) {
        let filter = self.filter();
        let query = filter_query_parts(&filter).join("&");
        let path = format!("{}/stats?{query}", self.path);
        self.fetch(|s| &mut s.stats, path, parse_stats);
    }

    /// Makes the log reload itself every [`LIVE_INTERVAL`]. On native targets a thread does it; on the web the app calls
    /// [`AuditController::live_tick`] from its own timer.
    pub fn start_live(&self) {
        let token = self.update(|s| {
            s.live = true;
            s.live_token += 1;
            s.live_token
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctl = self.clone();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(LIVE_INTERVAL);
                    if !ctl.live_running(token) {
                        break;
                    }
                    ctl.live_tick();
                }
            });
        }
        #[cfg(target_arch = "wasm32")]
        let _ = token;
    }

    /// Stops the live refresh.
    pub fn stop_live(&self) {
        self.update(|s| {
            s.live = false;
            s.live_token += 1;
        });
    }

    /// One live refresh, when live is on and the log is not already loading or refreshing. With rows loaded it fetches only
    /// the events newer than the newest one, and puts them before the rows: the loaded pages, the cursor and the expanded
    /// rows stay as they are. With no rows loaded yet it loads the first page.
    pub fn live_tick(&self) {
        let (newest, filter, generation) = {
            let mut s = lock(&self.state);
            if !s.live || s.log.loading || s.live_busy {
                return;
            }
            let newest = newest_at(&s.log.events);
            if newest.is_some() {
                s.live_busy = true;
            }
            (newest, s.filter.clone(), s.log.generation)
        };
        match newest {
            Some(newest) => self.request_live(newest, filter, generation),
            None => self.refresh(),
        }
    }

    /// Fetches the events at or after `newest` (the server's `after` is inclusive, so the row already loaded comes back and is
    /// dropped). A reply after the log was reloaded or re-filtered is dropped. A page of more than [`PAGE_SIZE`] new events
    /// keeps only its first page; the rest are caught up by the next refresh.
    fn request_live(&self, newest: String, mut filter: AuditFilter, generation: u64) {
        filter.after = newest;
        let path = format!("{}?{}", self.path, query_string(&filter, None, PAGE_SIZE));
        let ctl = self.clone();
        self.transport.get(
            &path,
            Box::new(move |res: Result<Value, AuditError>| {
                let parsed = res.and_then(|v| parse_page(&v));
                ctl.update(|s| {
                    s.live_busy = false;
                    let pages = &mut s.log;
                    if pages.generation != generation {
                        return;
                    }
                    match parsed {
                        Ok(page) => {
                            let known: BTreeSet<String> =
                                pages.events.iter().map(|e| e.id.clone()).collect();
                            let mut merged: Vec<AuditEvent> = page
                                .events
                                .into_iter()
                                .filter(|e| !known.contains(&e.id))
                                .collect();
                            merged.append(&mut pages.events);
                            pages.events = merged;
                        }
                        Err(e) => pages.error = e.message,
                    }
                });
            }),
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn live_running(&self, token: u64) -> bool {
        let s = lock(&self.state);
        s.live && s.live_token == token
    }

    // --- Settings -----------------------------------------------------------------------------------------------------

    /// Reads the settings into the view.
    pub fn load_settings(&self) {
        let path = format!("{}/settings", self.path);
        self.fetch(|s| &mut s.settings, path, parse_settings);
    }

    /// Writes the whole settings. The reply (or the settings sent, when the reply carries none) replaces the view's copy.
    pub fn save_settings(&self, settings: AuditSettings) {
        let body = settings_to_json(&settings);
        let generation = self.update(|s| {
            s.settings.busy = true;
            s.settings.generation += 1;
            s.settings.generation
        });
        let ctl = self.clone();
        self.transport.put(
            &format!("{}/settings", self.path),
            body,
            Box::new(move |res: Result<Value, AuditError>| {
                ctl.update(|s| {
                    if s.settings.generation != generation {
                        return;
                    }
                    s.settings.busy = false;
                    match res {
                        Ok(v) => {
                            s.settings.value = Some(parse_settings(&v).unwrap_or(settings));
                            s.notice = "Settings saved.".to_owned();
                        }
                        Err(e) => s.notice = e.message,
                    }
                });
            }),
        );
    }

    /// Sets a retention period for `area` (`*` for every area). `text` is the days, or blank to keep forever.
    pub fn set_retention(&self, area: &str, text: &str) {
        let area = area.trim().to_owned();
        if area.is_empty() {
            return self.say("Name an area, or * for every area.");
        }
        match parse_retention_days(text) {
            Ok(days) => self.edit_settings(move |settings| {
                settings.retention.insert(area, days);
            }),
            Err(message) => self.say(message),
        }
    }

    pub fn set_log_reads(&self, on: bool) {
        self.edit_settings(move |settings| settings.log_reads = on);
    }

    /// Adds an alert rule, or replaces the rule with the same id. The controller sets the id of a new rule. A rule that
    /// already exists keeps its stored `enabled`: the switch is [`AuditController::set_alert_rule_enabled`].
    pub fn save_alert_rule(&self, mut rule: AlertRule) {
        rule.name = rule.name.trim().to_owned();
        if rule.name.is_empty() {
            return self.say("Name the alert rule.");
        }
        if rule.threshold_count == 0 || rule.window_minutes == 0 {
            return self.say("The threshold is a count and a window, both at least 1.");
        }
        self.edit_settings(move |settings| {
            if rule.id.is_empty() {
                rule.id = fresh_id("rule", settings.alert_rules.iter().map(|r| r.id.clone()));
            } else if let Some(stored) = settings.alert_rules.iter().find(|r| r.id == rule.id) {
                rule.enabled = stored.enabled;
            }
            let id = rule.id.clone();
            upsert(&mut settings.alert_rules, |r| r.id == id, rule);
        });
    }

    /// Saves an alert rule from the form's text (see [`AlertRuleForm`]). A blank `id` adds a rule; an id that is set edits that rule in place.
    /// The threshold is a count within a window of minutes. Blank area, action and actor match any.
    pub fn save_alert_rule_form(&self, form: AlertRuleForm<'_>) {
        let AlertRuleForm {
            id,
            name,
            area,
            action,
            actor,
            count,
            window_minutes,
        } = form;
        let (Some(threshold_count), Some(window)) =
            (parse_positive(count), parse_positive(window_minutes))
        else {
            return self
                .say("The threshold is a count and a window, both whole numbers of at least 1.");
        };
        if !actor.trim().is_empty() && !is_uuid(actor.trim()) {
            return self.say("actor is a user id (UUID).");
        }
        self.save_alert_rule(AlertRule {
            id: id.trim().to_owned(),
            name: name.to_owned(),
            enabled: true,
            area: area.trim().to_owned(),
            action: action.trim().to_owned(),
            actor: actor.trim().to_owned(),
            threshold_count,
            window_minutes: window,
        });
    }

    pub fn set_alert_rule_enabled(&self, id: &str, on: bool) {
        let id = id.to_owned();
        self.edit_settings(move |settings| {
            if let Some(rule) = settings.alert_rules.iter_mut().find(|r| r.id == id) {
                rule.enabled = on;
            }
        });
    }

    pub fn remove_alert_rule(&self, id: &str) {
        let id = id.to_owned();
        self.edit_settings(move |settings| settings.alert_rules.retain(|r| r.id != id));
    }

    /// Saves a schedule that exports to a drive folder. A blank `id` adds a schedule that exports the filter in effect; an
    /// id that is set edits that schedule's name, format, cadence and destination in place (its filter, switch and last run
    /// are kept). `export_format` is an [`ExportFormat::key`], `cadence` is `daily`, `weekly` or `monthly`, and a blank
    /// `folder_id` saves to the drive's root.
    pub fn save_schedule_form(
        &self,
        id: &str,
        name: &str,
        export_format: &str,
        cadence: &str,
        drive_id: &str,
        folder_id: &str,
    ) {
        let id = id.trim().to_owned();
        let name = name.trim().to_owned();
        if name.is_empty() {
            return self.say("Name the schedule.");
        }
        if ExportFormat::from_key(export_format.trim()).is_none() {
            return self.say("The format is csv, jsonl, xlsx or pdf.");
        }
        let cadence = cadence.trim().to_owned();
        if !matches!(cadence.as_str(), "daily" | "weekly" | "monthly") {
            return self.say("The cadence is daily, weekly or monthly.");
        }
        let drive_id = drive_id.trim().to_owned();
        if drive_id.is_empty() {
            return self.say("Give the drive id the export is saved to.");
        }
        let folder = folder_id.trim();
        let schedule = Schedule {
            id: String::new(),
            name,
            enabled: true,
            format: export_format.trim().to_owned(),
            cadence,
            filter: self.filter(),
            drive_id,
            folder_id: (!folder.is_empty()).then(|| folder.to_owned()),
            last_run_at: None,
        };
        self.edit_settings(move |settings| {
            let mut schedule = schedule;
            let stored = (!id.is_empty())
                .then(|| settings.schedules.iter().position(|s| s.id == id))
                .flatten();
            match stored {
                Some(i) => {
                    let kept = &mut settings.schedules[i];
                    kept.name = schedule.name;
                    kept.format = schedule.format;
                    kept.cadence = schedule.cadence;
                    kept.drive_id = schedule.drive_id;
                    kept.folder_id = schedule.folder_id;
                }
                None => {
                    schedule.id =
                        fresh_id("schedule", settings.schedules.iter().map(|s| s.id.clone()));
                    settings.schedules.push(schedule);
                }
            }
        });
    }

    pub fn set_schedule_enabled(&self, id: &str, on: bool) {
        let id = id.to_owned();
        self.edit_settings(move |settings| {
            if let Some(schedule) = settings.schedules.iter_mut().find(|s| s.id == id) {
                schedule.enabled = on;
            }
        });
    }

    pub fn remove_schedule(&self, id: &str) {
        let id = id.to_owned();
        self.edit_settings(move |settings| settings.schedules.retain(|s| s.id != id));
    }

    /// Deletes the events of `area` (`*` for every area) older than `older_than_days`. The log reloads after.
    pub fn purge(&self, area: &str, older_than_days: &str) {
        let area = area.trim().to_owned();
        if area.is_empty() {
            return self.say("Name an area, or * for every area.");
        }
        let Some(days) = parse_positive(older_than_days) else {
            return self.say("Purge takes a number of days, at least 1.");
        };
        let ctl = self.clone();
        self.transport.post(
            &format!("{}/purge", self.path),
            json!({ "area": area, "olderThanDays": days }),
            Box::new(move |res: Result<Value, AuditError>| {
                let purged = res.and_then(|v| {
                    v.get("purged")
                        .and_then(Value::as_u64)
                        .ok_or_else(malformed)
                });
                match purged {
                    Ok(n) => {
                        ctl.say(format!("Purged {n} events."));
                        ctl.refresh();
                    }
                    Err(e) => ctl.say(e.message),
                }
            }),
        );
    }

    // --- Saved filters -----------------------------------------------------------------------------------------------

    /// Saves the current filter under `name`, replacing a saved filter of that name.
    pub fn save_filter(&self, name: &str) {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return self.say("Name the filter first.");
        }
        let list = self.update(|s| {
            let filter = s.filter.clone();
            let existing = s.saved.iter().position(|(n, _)| *n == name);
            match existing {
                Some(i) => s.saved[i].1 = filter,
                None => s.saved.push((name, filter)),
            }
            s.saved.clone()
        });
        self.store_saved(&list);
    }

    /// Deletes the saved filter `name`.
    pub fn delete_filter(&self, name: &str) {
        let name = name.to_owned();
        let list = self.update(|s| {
            s.saved.retain(|(n, _)| *n != name);
            s.saved.clone()
        });
        self.store_saved(&list);
    }

    /// Applies the saved filter `name` and loads the first page.
    pub fn apply_filter(&self, name: &str) {
        let found = lock(&self.state)
            .saved
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, filter)| filter.clone());
        match found {
            Some(filter) => self.set_filter(filter),
            None => self.say("That saved filter is gone."),
        }
    }

    fn store_saved(&self, list: &[(String, AuditFilter)]) {
        if let Some(store) = &self.store {
            store.save(list);
        }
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

    /// Shows `text` as the notice line. An app uses it for the result of its own steps: a saved export, a failed export.
    pub fn set_notice(&self, text: impl Into<String>) {
        self.say(text);
    }

    /// Sets the notice line the page shows for the last action.
    fn say(&self, text: impl Into<String>) {
        let text = text.into();
        self.update(|s| s.notice = text);
    }

    /// Changes the settings copy and writes it. The copy must have been loaded first.
    fn edit_settings(&self, edit: impl FnOnce(&mut AuditSettings)) {
        let current = self.update(|s| s.settings.value.clone());
        match current {
            Some(mut next) => {
                edit(&mut next);
                self.save_settings(next);
            }
            None => self.say("Load the audit settings first."),
        }
    }

    /// Reads one JSON value into a single-value slot. A reply from an older read is dropped.
    fn fetch<T: Send + 'static>(
        &self,
        slot: fn(&mut AuditState) -> &mut Slot<T>,
        path: String,
        parse: fn(&Value) -> Result<T, AuditError>,
    ) {
        let generation = self.update(|s| {
            let target = slot(s);
            target.busy = true;
            target.generation += 1;
            target.generation
        });
        let ctl = self.clone();
        self.transport.get(
            &path,
            Box::new(move |res: Result<Value, AuditError>| {
                let parsed = res.and_then(|v| parse(&v));
                ctl.update(|s| {
                    if slot(s).generation != generation {
                        return;
                    }
                    match parsed {
                        Ok(value) => {
                            let target = slot(s);
                            target.busy = false;
                            target.value = Some(value);
                        }
                        Err(e) => {
                            slot(s).busy = false;
                            s.notice = e.message;
                        }
                    }
                });
            }),
        );
    }

    fn request_feed(&self, feed: Feed, append: bool) {
        let plan = self.update(|s| {
            let filter = s.filter.clone();
            let pages = feed.pages(s);
            if append && (pages.loading || pages.cursor.is_none()) {
                return None;
            }
            if !append {
                pages.generation += 1;
                pages.events.clear();
                pages.cursor = None;
            }
            pages.loading = true;
            pages.error.clear();
            let cursor = if append { pages.cursor.clone() } else { None };
            Some((pages.generation, cursor, filter))
        });
        let Some((generation, cursor, filter)) = plan else {
            return;
        };
        let path = match feed {
            Feed::Log => format!(
                "{}?{}",
                self.path,
                query_string(&filter, cursor.as_deref(), PAGE_SIZE)
            ),
            Feed::Alerts => format!(
                "{}/alerts?{}",
                self.path,
                alerts_query(cursor.as_deref(), PAGE_SIZE)
            ),
        };
        let ctl = self.clone();
        self.transport.get(
            &path,
            Box::new(move |res: Result<Value, AuditError>| {
                let parsed = res.and_then(|v| parse_page(&v));
                ctl.update(|s| {
                    let pages = feed.pages(s);
                    if pages.generation != generation {
                        return;
                    }
                    pages.loading = false;
                    match parsed {
                        Ok(page) => {
                            pages.cursor = page.next;
                            pages.events.extend(page.events);
                        }
                        Err(e) => pages.error = e.message,
                    }
                });
            }),
        );
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Slint glue
// ---------------------------------------------------------------------------------------------------------------------

/// The Slint side of the audit page, written once for both apps. An app expands it in its window module, where its own
/// generated types are in scope: `AuditPanel`, the `Audit*Item` structs and `SelectItem` (the generated types differ per
/// crate, so this cannot be a generic function). The module must also import `slint::ComponentHandle`.
///
/// - `$ui` is the app's window type.
/// - `$with` is a function the app defines as `fn name(f: impl FnOnce(&AuditController))`. It runs `f` with the app's
///   controller on the UI thread, and does nothing when there is none.
///
/// The expansion defines `push_audit(ui, &AuditView)`, which draws the state, and `wire_audit(ui)`, which connects the
/// page's callbacks. The app calls `push_audit` from its render and `wire_audit` once when the window is built.
#[macro_export]
macro_rules! audit_panel_glue {
    ($ui:ty, $with:ident) => {
        fn audit_model<T: ::std::clone::Clone + 'static>(
            rows: ::std::vec::Vec<T>,
        ) -> ::slint::ModelRc<T> {
            ::slint::ModelRc::new(::slint::VecModel::from(rows))
        }

        /// A count as the Slint integer, clamped.
        fn audit_int(n: u64) -> i32 {
            i32::try_from(n).unwrap_or(i32::MAX)
        }

        /// The bars of one stats list, each scaled to the largest.
        fn audit_buckets(list: &[$crate::StatBucket]) -> ::slint::ModelRc<AuditBucketItem> {
            let largest = list.iter().map(|b| b.count).max().unwrap_or(0).max(1);
            audit_model(
                list.iter()
                    .map(|b| AuditBucketItem {
                        key: b.key.as_str().into(),
                        label: b.label.as_str().into(),
                        count: audit_int(b.count),
                        share: b.count as f32 / largest as f32,
                    })
                    .collect(),
            )
        }

        /// The filter as one line, for a schedule's row: its non-blank text fields.
        fn audit_filter_text(filter: &$crate::AuditFilter) -> String {
            [
                filter.area.as_str(),
                filter.action.as_str(),
                filter.actor.as_str(),
                filter.target_kind.as_str(),
                filter.q.as_str(),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<&str>>()
            .join(" ")
        }

        fn audit_saved_option(name: &str) -> SelectItem {
            SelectItem {
                value: name.into(),
                label: name.into(),
                icon: "".into(),
                badge: "".into(),
                disabled: false,
                group: "".into(),
                avatar: Default::default(),
            }
        }

        /// One table row for the list: the row's event, and its group's events.
        fn audit_row_item(row: &$crate::AuditRow) -> AuditRowItem {
            AuditRowItem {
                event: audit_event_item(row),
                count: audit_int(row.count as u64),
                children: audit_model(row.children.iter().map(audit_event_item).collect()),
            }
        }

        /// One event's text for the list and its expanded view.
        fn audit_event_item(row: &$crate::AuditRow) -> AuditEventItem {
            AuditEventItem {
                id: row.id.as_str().into(),
                at: row.at.as_str().into(),
                actor: row.actor.as_str().into(),
                area: row.area.as_str().into(),
                action: row.action.as_str().into(),
                target_kind: row.target_kind.as_str().into(),
                target_id: row.target_id.as_str().into(),
                target: row.target.as_str().into(),
                scope: row.scope.as_str().into(),
                detail: row.detail.as_str().into(),
                diff: row.diff.as_str().into(),
                ip: row.ip.as_str().into(),
                user_agent: row.user_agent.as_str().into(),
                request_id: row.request_id.as_str().into(),
                hash: row.hash.as_str().into(),
            }
        }

        /// The filter the fields hold now (UI thread).
        fn read_audit_filter(ui: &$ui) -> $crate::AuditFilter {
            let panel = ui.global::<AuditPanel>();
            $crate::AuditFilter {
                area: panel.get_area().to_string(),
                action: panel.get_action().to_string(),
                actor: panel.get_actor().to_string(),
                scope: panel.get_scope().to_string(),
                target_kind: panel.get_target_kind().to_string(),
                target_id: panel.get_target_id().to_string(),
                q: panel.get_query().to_string(),
                after: panel.get_after().to_string(),
                before: panel.get_before().to_string(),
            }
        }

        /// Writes a filter into the fields, for a filter that came from outside them (UI thread).
        fn show_audit_filter(ui: &$ui, filter: &$crate::AuditFilter) {
            let panel = ui.global::<AuditPanel>();
            panel.set_area(filter.area.as_str().into());
            panel.set_action(filter.action.as_str().into());
            panel.set_actor(filter.actor.as_str().into());
            panel.set_scope(filter.scope.as_str().into());
            panel.set_target_kind(filter.target_kind.as_str().into());
            panel.set_target_id(filter.target_id.as_str().into());
            panel.set_query(filter.q.as_str().into());
            panel.set_after(filter.after.as_str().into());
            panel.set_before(filter.before.as_str().into());
        }

        /// Saves an export through the native save dialog, then writes the bytes to the chosen file. UI thread.
        fn save_audit_export(
            audit: &$crate::AuditController,
            format: $crate::ExportFormat,
            bytes: &[u8],
        ) {
            let name = format!("audit-log.{}", format.key());
            let extensions: &[&str] = &[format.key()];
            let filter: &[(&str, &[&str])] = &[(format.label(), extensions)];
            let Some(path) = ::rimelight_platform::save_file_dialog(&name, filter) else {
                return;
            };
            let notice = match ::std::fs::write(&path, bytes) {
                Ok(()) => format!("Saved {}.", path.display()),
                Err(error) => format!("Could not save the file: {error}"),
            };
            audit.set_notice(notice);
        }

        /// Draws the audit page's state into the window (UI thread). The filter fields are left as the person typed them.
        fn push_audit(ui: &$ui, view: &$crate::AuditView) {
            let panel = ui.global::<AuditPanel>();
            panel.set_rows(audit_model(view.rows.iter().map(audit_row_item).collect()));
            panel.set_has_more(view.has_more);
            panel.set_loading(view.loading);
            panel.set_error(view.error.as_str().into());
            panel.set_saved(audit_model(
                view.saved
                    .iter()
                    .map(|(name, _)| audit_saved_option(name))
                    .collect(),
            ));
            panel.set_live(view.live);

            panel.set_verifying(view.verifying);
            if let Some(verify) = &view.verify {
                panel.set_verify_known(true);
                panel.set_verify_ok(verify.ok);
                panel.set_verify_checked(audit_int(verify.checked));
                panel.set_verify_bad_seq(verify.first_bad_seq.map_or(-1, audit_int));
            }

            panel.set_alerts(audit_model(
                view.alerts.iter().map(audit_row_item).collect(),
            ));
            panel.set_alerts_has_more(view.alerts_has_more);
            panel.set_alerts_loading(view.alerts_loading);
            panel.set_alerts_error(view.alerts_error.as_str().into());

            panel.set_stats_loading(view.stats_loading);
            if let Some(stats) = &view.stats {
                panel.set_stats_areas(audit_buckets(&stats.by_area));
                panel.set_stats_actors(audit_buckets(&stats.by_actor));
                panel.set_stats_days(audit_buckets(&stats.by_day));
            }

            panel.set_settings_loading(view.settings_loading);
            panel.set_settings_known(view.settings.is_some());
            if let Some(settings) = &view.settings {
                panel.set_retention(audit_model(
                    settings
                        .retention
                        .iter()
                        .map(|(area, days)| AuditRetentionItem {
                            area: area.as_str().into(),
                            days: match days {
                                Some(d) => d.to_string(),
                                None => String::new(),
                            }
                            .into(),
                        })
                        .collect(),
                ));
                panel.set_log_reads(settings.log_reads);
                panel.set_rules(audit_model(
                    settings
                        .alert_rules
                        .iter()
                        .map(|r| AuditRuleItem {
                            id: r.id.as_str().into(),
                            name: r.name.as_str().into(),
                            enabled: r.enabled,
                            area: r.area.as_str().into(),
                            action: r.action.as_str().into(),
                            actor: r.actor.as_str().into(),
                            count: audit_int(u64::from(r.threshold_count)),
                            window_minutes: audit_int(u64::from(r.window_minutes)),
                        })
                        .collect(),
                ));
                panel.set_schedules(audit_model(
                    settings
                        .schedules
                        .iter()
                        .map(|s| AuditScheduleItem {
                            id: s.id.as_str().into(),
                            name: s.name.as_str().into(),
                            enabled: s.enabled,
                            format: s.format.as_str().into(),
                            cadence: s.cadence.as_str().into(),
                            drive_id: s.drive_id.as_str().into(),
                            folder_id: s.folder_id.clone().unwrap_or_default().into(),
                            filter_text: audit_filter_text(&s.filter).into(),
                            last_run: s.last_run_at.clone().unwrap_or_default().into(),
                        })
                        .collect(),
                ));
            }

            panel.set_notice(view.notice.as_str().into());
        }

        /// Connects the audit page's callbacks. Each one reaches the controller through `$with`, on the UI thread.
        fn wire_audit(ui: &$ui) {
            let panel = ui.global::<AuditPanel>();

            let weak = ui.as_weak();
            panel.on_apply(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                ui.global::<AuditPanel>().set_expanded_id("".into());
                let filter = read_audit_filter(&ui);
                $with(move |audit| audit.set_filter(filter));
            });

            let weak = ui.as_weak();
            panel.on_clear(move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                show_audit_filter(&ui, &$crate::AuditFilter::default());
                ui.global::<AuditPanel>().set_expanded_id("".into());
                $with(|audit| audit.set_filter($crate::AuditFilter::default()));
            });

            panel.on_load_more(|| $with(|audit| audit.load_more()));

            let weak = ui.as_weak();
            panel.on_saved_apply(move |name| {
                $with(|audit| {
                    audit.apply_filter(name.as_str());
                    if let Some(ui) = weak.upgrade() {
                        show_audit_filter(&ui, &audit.filter());
                        ui.global::<AuditPanel>().set_expanded_id("".into());
                    }
                });
            });

            let weak = ui.as_weak();
            panel.on_saved_save(move |name| {
                $with(|audit| audit.save_filter(name.as_str()));
                if let Some(ui) = weak.upgrade() {
                    ui.global::<AuditPanel>().set_saved_name("".into());
                }
            });

            let weak = ui.as_weak();
            panel.on_saved_delete(move |name| {
                $with(|audit| audit.delete_filter(name.as_str()));
                if let Some(ui) = weak.upgrade() {
                    ui.global::<AuditPanel>().set_saved_picked("".into());
                }
            });

            let weak = ui.as_weak();
            panel.on_target_history(move |kind, id| {
                $with(|audit| {
                    audit.for_target(kind.as_str(), id.as_str());
                    if let Some(ui) = weak.upgrade() {
                        show_audit_filter(&ui, &audit.filter());
                        ui.global::<AuditPanel>().set_expanded_id("".into());
                    }
                });
            });

            panel.on_live_changed(|on| {
                $with(move |audit| {
                    if on {
                        audit.start_live();
                    } else {
                        audit.stop_live();
                    }
                })
            });

            panel.on_export_picked(|key| {
                let Some(format) = $crate::ExportFormat::from_key(key.as_str()) else {
                    return;
                };
                $with(move |audit| {
                    let controller = audit.clone();
                    audit.export(format, move |result| {
                        // The save dialog is modal, so the file is saved on the event loop.
                        let _ = ::slint::invoke_from_event_loop(move || match result {
                            Ok(bytes) => save_audit_export(&controller, format, &bytes),
                            Err(error) => controller.set_notice(error.message),
                        });
                    });
                });
            });

            panel.on_verify(|| $with(|audit| audit.verify()));

            panel.on_panel_opened(|tab| {
                $with(|audit| match tab.as_str() {
                    "log" => audit.refresh(),
                    "alerts" => audit.load_alerts(),
                    "stats" => audit.stats(),
                    "settings" => audit.load_settings(),
                    _ => {}
                })
            });

            panel.on_alerts_load_more(|| $with(|audit| audit.load_more_alerts()));
            panel.on_retention_set(|area, days| {
                $with(|audit| audit.set_retention(area.as_str(), days.as_str()))
            });
            panel.on_log_reads_set(|on| $with(|audit| audit.set_log_reads(on)));
            panel.on_rule_save(|id, name, area, action, actor, count, window| {
                $with(|audit| {
                    audit.save_alert_rule_form($crate::AlertRuleForm {
                        id: id.as_str(),
                        name: name.as_str(),
                        area: area.as_str(),
                        action: action.as_str(),
                        actor: actor.as_str(),
                        count: count.as_str(),
                        window_minutes: window.as_str(),
                    })
                })
            });
            panel.on_rule_toggled(|id, on| {
                $with(|audit| audit.set_alert_rule_enabled(id.as_str(), on))
            });
            panel.on_rule_removed(|id| $with(|audit| audit.remove_alert_rule(id.as_str())));
            panel.on_schedule_save(|id, name, format, cadence, drive, folder| {
                $with(|audit| {
                    audit.save_schedule_form(
                        id.as_str(),
                        name.as_str(),
                        format.as_str(),
                        cadence.as_str(),
                        drive.as_str(),
                        folder.as_str(),
                    )
                })
            });
            panel.on_schedule_toggled(|id, on| {
                $with(|audit| audit.set_schedule_enabled(id.as_str(), on))
            });
            panel.on_schedule_removed(|id| $with(|audit| audit.remove_schedule(id.as_str())));
            panel.on_purge(|area, days| $with(|audit| audit.purge(area.as_str(), days.as_str())));
        }
    };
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
        /// The body of every PUT and POST, with its path.
        bodies: Mutex<Vec<(String, Value)>>,
        hold: Mutex<bool>,
        held: Mutex<Vec<(JsonReply, Answer)>>,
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

        fn bodies(&self) -> Vec<(String, Value)> {
            self.bodies.lock().unwrap().clone()
        }

        fn release_held(&self) {
            let held = std::mem::take(&mut *self.held.lock().unwrap());
            for (reply, answer) in held.into_iter().rev() {
                reply(answer);
            }
        }
    }

    impl AuditTransport for Fake {
        fn get(&self, path: &str, reply: JsonReply) {
            self.log.lock().unwrap().push(path.to_owned());
            let answer = self.respond(path);
            let hold = *self.hold.lock().unwrap();
            if hold {
                self.held.lock().unwrap().push((reply, answer));
            } else {
                reply(answer);
            }
        }

        fn get_bytes(&self, path: &str, reply: BytesReply) {
            self.log.lock().unwrap().push(path.to_owned());
            reply(Ok(b"file-bytes".to_vec()));
        }

        /// A PUT is answered with its own body, as the server echoes the settings it stored.
        fn put(&self, path: &str, body: Value, reply: JsonReply) {
            self.bodies
                .lock()
                .unwrap()
                .push((path.to_owned(), body.clone()));
            reply(Ok(body));
        }

        fn post(&self, path: &str, body: Value, reply: JsonReply) {
            self.bodies.lock().unwrap().push((path.to_owned(), body));
            reply(self.respond(path));
        }
    }

    /// A saved-filter store that keeps its list in memory.
    #[derive(Default)]
    struct Memory(Mutex<Vec<(String, AuditFilter)>>);

    impl SavedFilters for Memory {
        fn load(&self) -> Vec<(String, AuditFilter)> {
            self.0.lock().unwrap().clone()
        }

        fn save(&self, filters: &[(String, AuditFilter)]) {
            *self.0.lock().unwrap() = filters.to_vec();
        }
    }

    fn noop() -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }

    const SPACE: &str = "/v1/admin/audit";
    const PERSONAL: &str = "/api/admin/audit";
    const ADA: &str = "11111111-2222-3333-4444-555555555555";

    fn space_event(id: &str, at: &str) -> Value {
        json!({
            "id": id,
            "seq": 1,
            "at": at,
            "actor": { "id": ADA, "name": "Ada" },
            "area": "drive-admin",
            "action": "tag.create",
            "targetKind": "drive_tag",
            "targetId": "t-1",
            "scope": null,
            "detail": { "name": "Work" },
            "ip": "10.0.0.2",
            "userAgent": "agent/1",
            "requestId": "req-9",
            "prevHash": null,
            "hash": "0123456789abcdef0123",
        })
    }

    fn personal_event(id: &str, at: &str) -> Value {
        json!({
            "id": id,
            "seq": 2,
            "at": at,
            "actor": { "id": ADA, "name": null },
            "area": "drive",
            "action": "tag.delete",
            "targetKind": "tag",
            "targetId": "t-2",
            "scope": null,
            "detail": {},
            "ip": null,
            "userAgent": null,
            "requestId": null,
            "prevHash": "aa",
            "hash": "bb",
        })
    }

    fn page(events: Vec<Value>, next: Option<&str>) -> Answer {
        Ok(json!({ "events": events, "next": next }))
    }

    fn controller(f: &Arc<Fake>, path: &str) -> AuditController {
        let t: Arc<dyn AuditTransport> = f.clone();
        AuditController::new(t, path, noop())
    }

    fn event_of(v: Value) -> AuditEvent {
        parse_page(&json!({ "events": [v], "next": null }))
            .unwrap()
            .events
            .remove(0)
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
        assert_eq!(parsed.events[0].user_agent.as_deref(), Some("agent/1"));
        assert_eq!(parsed.events[1].prev_hash, "aa");
    }

    #[test]
    fn a_legacy_row_without_a_hash_chain_parses_with_empty_hashes() {
        let mut v = space_event("old", "2026-12-01T10:00:00Z");
        v["prevHash"] = Value::Null;
        v["hash"] = Value::Null;
        let event = event_of(v.clone());
        assert_eq!(event.hash, "");
        assert_eq!(event.prev_hash, "");
        assert_eq!(row_of(&event).hash, "");

        v["seq"] = Value::Null;
        assert!(
            parse_page(&json!({ "events": [v], "next": null })).is_err(),
            "seq is still required"
        );
    }

    #[test]
    fn a_system_event_has_no_actor() {
        let mut v = space_event("e3", "2026-12-04T10:00:00Z");
        v["actor"] = Value::Null;
        v["area"] = json!("drive-admin");
        v["scope"] = json!("org:org");
        let row = row_of(&event_of(v));
        assert_eq!(row.actor, "System");
        assert_eq!(row.scope, "org:org");
    }

    #[test]
    fn a_malformed_reply_is_an_error() {
        assert!(parse_page(&json!({ "nope": true })).is_err());
        assert!(parse_page(&json!({ "events": [{ "id": 3 }], "next": null })).is_err());
        assert!(parse_page(&json!({ "events": [], "next": 7 })).is_err());
    }

    #[test]
    fn query_skips_blanks_encodes_and_puts_the_cursor_after_the_filter() {
        let filter = AuditFilter {
            area: " drive admin ".to_owned(),
            actor: "  ".to_owned(),
            after: "2026-01-01T00:00:00Z".to_owned(),
            q: "a&b".to_owned(),
            ..AuditFilter::default()
        };
        assert_eq!(
            query_string(&filter, None, 50),
            "area=drive%20admin&q=a%26b&after=2026-01-01T00%3A00%3A00Z&limit=50"
        );
        assert_eq!(
            query_string(&filter, Some("opaque/cursor=="), 20),
            "area=drive%20admin&q=a%26b&after=2026-01-01T00%3A00%3A00Z&cursor=opaque%2Fcursor%3D%3D&limit=20"
        );
        assert_eq!(query_string(&AuditFilter::default(), None, 50), "limit=50");
    }

    #[test]
    fn the_target_and_scope_filters_use_the_servers_names() {
        let filter = AuditFilter {
            scope: "drive:1".to_owned(),
            target_kind: "file".to_owned(),
            target_id: "f-9".to_owned(),
            ..AuditFilter::default()
        };
        assert_eq!(
            query_string(&filter, None, 50),
            "scope=drive%3A1&targetKind=file&targetId=f-9&limit=50"
        );
        assert_eq!(
            export_query(ExportFormat::Pdf, &filter),
            "format=pdf&scope=drive%3A1&targetKind=file&targetId=f-9"
        );
    }

    #[test]
    fn check_filter_refuses_a_bad_actor_or_date() {
        let bad_actor = AuditFilter {
            actor: "ada".to_owned(),
            ..AuditFilter::default()
        };
        assert!(check_filter(&bad_actor).unwrap_err().contains("UUID"));

        let bad_after = AuditFilter {
            after: "yesterday".to_owned(),
            ..AuditFilter::default()
        };
        assert!(check_filter(&bad_after).unwrap_err().contains("after"));

        let good = AuditFilter {
            actor: format!(" {ADA} "),
            before: "2026-12-01T00:00:00Z".to_owned(),
            ..AuditFilter::default()
        };
        let clean = check_filter(&good).unwrap();
        assert_eq!(clean.actor, ADA);
    }

    #[test]
    fn instants_convert_to_milliseconds() {
        assert_eq!(instant_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(instant_ms("1970-01-01T00:01:00.5Z"), Some(60_500));
        assert_eq!(
            instant_ms("2026-12-04T10:00:00.000Z"),
            Some(1_796_378_400_000)
        );
        assert_eq!(instant_ms("2026-12-04 10:00:00Z"), None);
        assert_eq!(instant_ms("2026-12-04T10:00:00+01:00"), None);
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
        assert_eq!(view.rows[0].actor, ADA);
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
            Some("cursor-2"),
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
        assert_eq!(requested[1], "/v1/admin/audit?cursor=cursor-2&limit=50");
        assert!(!requested[1].contains("before="));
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
                Some("c1"),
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
                page(vec![space_event("e1", "2026-12-04T10:00:00Z")], Some("c1")),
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
        let row = row_of(&event_of(personal_event("e2", "2026-12-03T09:00:00Z")));
        assert_eq!(row.actor, ADA);
        assert_eq!(row.target, "tag: t-2");
        assert_eq!(row.hash, "bb");
    }

    #[test]
    fn a_non_empty_detail_is_pretty_printed_and_the_hash_is_shortened() {
        let row = row_of(&event_of(space_event("e1", "2026-12-04T10:00:00Z")));
        assert!(row.detail.contains("\"name\": \"Work\""), "{}", row.detail);
        assert!(row.detail.contains('\n'));
        assert_eq!(row.hash, "0123456789ab");
        assert_eq!(row.ip, "10.0.0.2");
    }

    #[test]
    fn consecutive_events_with_the_same_actor_and_action_group_within_a_minute() {
        let events = vec![
            event_of(space_event("a", "2026-12-04T10:00:50Z")),
            event_of(space_event("b", "2026-12-04T10:00:00Z")),
            event_of(space_event("c", "2026-12-04T09:59:55Z")),
            event_of(space_event("d", "2026-12-04T09:00:00Z")),
        ];
        let rows = group_rows(&events);
        assert_eq!(rows.len(), 2, "the hour-long gap starts a new row");
        assert_eq!(rows[0].count, 3);
        assert_eq!(rows[0].id, "a", "a group is named by its newest event");
        assert_eq!(rows[0].children.len(), 3);
        assert_eq!(rows[0].detail, "", "a group has no detail of its own");
        assert_eq!(rows[1].count, 1);
        assert!(rows[1].children.is_empty());
    }

    #[test]
    fn a_group_is_bounded_by_its_first_event_not_its_neighbour() {
        // Each step is under a minute, but the third event is 85 seconds after the first, so it opens a new row.
        let events = vec![
            event_of(space_event("a", "2026-12-04T10:01:30Z")),
            event_of(space_event("b", "2026-12-04T10:00:45Z")),
            event_of(space_event("c", "2026-12-04T10:00:05Z")),
            event_of(space_event("d", "2026-12-04T10:00:04Z")),
        ];
        let rows = group_rows(&events);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].count, 2);
        assert_eq!(rows[0].id, "a");
        assert_eq!(rows[1].count, 2);
        assert_eq!(rows[1].id, "c", "the third event starts the next group");
    }

    #[test]
    fn a_different_action_or_actor_breaks_a_group() {
        let mut other_action = space_event("b", "2026-12-04T10:00:00Z");
        other_action["action"] = json!("tag.delete");
        let mut other_actor = space_event("c", "2026-12-04T10:00:00Z");
        other_actor["actor"] = Value::Null;
        let events = vec![
            event_of(space_event("a", "2026-12-04T10:00:10Z")),
            event_of(other_action),
            event_of(other_actor),
        ];
        assert_eq!(group_rows(&events).len(), 3);
    }

    #[test]
    fn a_diff_lists_only_the_fields_that_changed() {
        let detail = json!({
            "before": { "name": "Work", "color": "#ff0000", "sort": 1 },
            "after": { "name": "Home", "color": "#ff0000", "tags": ["a"] },
        });
        assert_eq!(
            diff_lines(&detail),
            vec![
                "name: Work → Home".to_owned(),
                "sort: 1 → null".to_owned(),
                "tags: null → [\"a\"]".to_owned(),
            ]
        );
        assert_eq!(
            diff_lines(&json!({ "before": "a", "after": "b" })),
            vec!["a → b".to_owned()]
        );
        assert!(diff_lines(&json!({ "before": { "x": 1 }, "after": { "x": 1 } })).is_empty());
        assert!(diff_lines(&json!({ "moved": 2 })).is_empty());
    }

    #[test]
    fn an_export_asks_for_the_format_and_the_filter() {
        let f = Arc::new(Fake::default());
        let ctl = controller(&f, SPACE);
        ctl.set_filter(AuditFilter {
            action: "tag.create".to_owned(),
            ..AuditFilter::default()
        });
        let got = Arc::new(Mutex::new(None));
        let slot = got.clone();
        ctl.export(ExportFormat::Xlsx, move |res| {
            *slot.lock().unwrap() = Some(res);
        });
        assert_eq!(
            f.requested().last().unwrap(),
            "/v1/admin/audit/export?format=xlsx&action=tag.create"
        );
        assert_eq!(
            got.lock().unwrap().take().unwrap().unwrap(),
            b"file-bytes".to_vec()
        );
    }

    #[test]
    fn stats_and_verify_read_into_the_view() {
        let f = Arc::new(Fake::default());
        f.pages(
            "/v1/admin/audit/verify",
            vec![Ok(json!({ "ok": false, "checked": 40, "firstBadSeq": 17 }))],
        );
        f.pages(
            "/v1/admin/audit/stats",
            vec![Ok(json!({
                "byArea": [{ "key": "drive-admin", "count": 4 }],
                "byActor": [{ "key": ADA, "name": "Ada", "count": 3 }],
                "byDay": [{ "day": "2026-12-04", "count": 4 }],
            }))],
        );
        let ctl = controller(&f, SPACE);
        ctl.verify();
        let view = ctl.view();
        assert_eq!(
            view.verify,
            Some(VerifyReport {
                ok: false,
                checked: 40,
                first_bad_seq: Some(17)
            })
        );
        ctl.stats();
        let stats = ctl.view().stats.unwrap();
        assert_eq!(stats.by_actor[0].label, "Ada");
        assert_eq!(stats.by_area[0].count, 4);
        assert_eq!(stats.by_day[0].label, "2026-12-04");
    }

    fn settings_json() -> Value {
        json!({
            "retention": { "*": 365, "drive": null },
            "logReads": false,
            "alertRules": [{
                "id": "rule-1", "name": "Many deletes", "enabled": true, "action": "file.delete",
                "threshold": { "count": 20, "windowMinutes": 10 },
            }],
            "schedules": [{
                "id": "schedule-1", "name": "Weekly", "enabled": true, "format": "csv", "cadence": "weekly",
                "filter": { "area": "drive" }, "driveId": "user:1", "folderId": null, "lastRunAt": null,
            }],
        })
    }

    #[test]
    fn settings_round_trip_through_json() {
        let parsed = parse_settings(&settings_json()).unwrap();
        assert_eq!(parsed.retention.get("*"), Some(&Some(365)));
        assert_eq!(parsed.retention.get("drive"), Some(&None));
        assert_eq!(parsed.alert_rules[0].area, "");
        assert_eq!(parsed.schedules[0].filter.area, "drive");
        assert_eq!(parse_settings(&settings_to_json(&parsed)).unwrap(), parsed);
    }

    #[test]
    fn settings_edits_are_written_whole() {
        let f = Arc::new(Fake::default());
        f.pages(
            "/api/admin/audit/settings",
            vec![Ok(settings_json()), Ok(settings_json())],
        );
        let ctl = controller(&f, PERSONAL);
        ctl.load_settings();
        ctl.set_log_reads(true);
        ctl.set_retention("drive", "30");
        ctl.remove_alert_rule("rule-1");
        ctl.save_alert_rule_form(AlertRuleForm {
            id: "",
            name: "Logins",
            area: "",
            action: "session.start",
            actor: "",
            count: "5",
            window_minutes: "60",
        });
        let bodies = f.bodies();
        assert_eq!(bodies.len(), 4);
        assert_eq!(bodies[0].0, "/api/admin/audit/settings");
        assert_eq!(bodies[0].1["logReads"], json!(true));
        assert_eq!(bodies[1].1["retention"]["drive"], json!(30));
        assert_eq!(bodies[2].1["alertRules"], json!([]));
        assert_eq!(bodies[3].1["alertRules"][0]["id"], json!("rule-1"));
        assert_eq!(bodies[3].1["alertRules"][0]["threshold"]["count"], json!(5));
        assert!(bodies[3].1["alertRules"][0].get("area").is_none());
    }

    #[test]
    fn a_saved_rule_or_schedule_edits_in_place_and_keeps_its_switch() {
        let f = Arc::new(Fake::default());
        let mut disabled = settings_json();
        disabled["alertRules"][0]["enabled"] = json!(false);
        disabled["schedules"][0]["lastRunAt"] = json!("2026-12-03T00:00:00Z");
        f.pages(
            "/api/admin/audit/settings",
            vec![Ok(disabled), Ok(settings_json())],
        );
        let ctl = controller(&f, PERSONAL);
        ctl.load_settings();
        ctl.save_alert_rule_form(AlertRuleForm {
            id: "rule-1",
            name: "Renamed",
            area: "",
            action: "file.delete",
            actor: "",
            count: "7",
            window_minutes: "15",
        });
        ctl.save_schedule_form("schedule-1", "Monthly", "pdf", "monthly", "user:2", "");

        let bodies = f.bodies();
        let rule = &bodies[0].1["alertRules"][0];
        assert_eq!(rule["id"], json!("rule-1"));
        assert_eq!(rule["name"], json!("Renamed"));
        assert_eq!(rule["enabled"], json!(false), "the switch is kept");
        assert_eq!(rule["threshold"]["count"], json!(7));
        assert_eq!(
            bodies[0].1["alertRules"].as_array().unwrap().len(),
            1,
            "edited, not added"
        );

        let schedule = &bodies[1].1["schedules"][0];
        assert_eq!(schedule["id"], json!("schedule-1"));
        assert_eq!(schedule["name"], json!("Monthly"));
        assert_eq!(schedule["format"], json!("pdf"));
        assert_eq!(schedule["driveId"], json!("user:2"));
        assert_eq!(
            schedule["lastRunAt"],
            json!("2026-12-03T00:00:00Z"),
            "the last run is kept"
        );
        assert_eq!(
            schedule["filter"],
            json!({ "area": "drive" }),
            "the filter is kept"
        );
        assert_eq!(bodies[1].1["schedules"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn settings_need_a_load_before_an_edit() {
        let f = Arc::new(Fake::default());
        let ctl = controller(&f, PERSONAL);
        ctl.set_log_reads(true);
        assert!(f.bodies().is_empty());
        assert!(ctl.view().notice.contains("Load"));
    }

    #[test]
    fn a_purge_posts_the_area_and_the_age_then_reloads() {
        let f = Arc::new(Fake::default());
        f.pages("/v1/admin/audit/purge", vec![Ok(json!({ "purged": 12 }))]);
        f.pages(SPACE, vec![page(vec![], None)]);
        let ctl = controller(&f, SPACE);
        ctl.purge("drive", "90");
        assert_eq!(
            f.bodies()[0].1,
            json!({ "area": "drive", "olderThanDays": 90 })
        );
        assert_eq!(ctl.view().notice, "Purged 12 events.");
        assert_eq!(f.requested().last().unwrap(), "/v1/admin/audit?limit=50");
        ctl.purge("drive", "0");
        assert!(ctl.view().notice.contains("at least 1"));
    }

    #[test]
    fn saved_filters_persist_through_the_app_store() {
        let f = Arc::new(Fake::default());
        let store = Arc::new(Memory::default());
        let t: Arc<dyn AuditTransport> = f.clone();
        let ctl = AuditController::new(t, SPACE, noop()).with_saved_filters(store.clone());
        f.pages(SPACE, vec![page(vec![], None)]);
        ctl.set_filter(AuditFilter {
            area: "drive".to_owned(),
            ..AuditFilter::default()
        });
        ctl.save_filter("  Drive changes ");
        assert_eq!(ctl.view().saved.len(), 1);
        assert_eq!(store.load()[0].0, "Drive changes");

        ctl.set_filter(AuditFilter::default());
        ctl.apply_filter("Drive changes");
        assert_eq!(ctl.filter().area, "drive");

        ctl.delete_filter("Drive changes");
        assert!(store.load().is_empty());
    }

    #[test]
    fn saved_filters_round_trip_through_json() {
        let list = vec![(
            "Mine".to_owned(),
            AuditFilter {
                actor: ADA.to_owned(),
                after: "2026-12-01T00:00:00Z".to_owned(),
                target_kind: "file".to_owned(),
                ..AuditFilter::default()
            },
        )];
        assert_eq!(saved_from_json(&saved_to_json(&list)), list);
        assert!(saved_from_json(&json!("nope")).is_empty());
    }

    #[test]
    fn for_target_filters_to_one_object() {
        let f = Arc::new(Fake::default());
        f.pages(SPACE, vec![page(vec![], None)]);
        let ctl = controller(&f, SPACE);
        ctl.for_target("file", "f-9");
        assert_eq!(
            f.requested().last().unwrap(),
            "/v1/admin/audit?targetKind=file&targetId=f-9&limit=50"
        );
    }

    #[test]
    fn the_alerts_page_by_cursor_too() {
        let f = Arc::new(Fake::default());
        f.pages(
            "/v1/admin/audit/alerts",
            vec![page(
                vec![space_event("al1", "2026-12-04T10:00:00Z")],
                Some("next-alert"),
            )],
        );
        let ctl = controller(&f, SPACE);
        ctl.load_alerts();
        assert_eq!(ctl.view().alerts.len(), 1);
        assert!(ctl.view().alerts_has_more);
        assert_eq!(f.requested()[0], "/v1/admin/audit/alerts?limit=50");
    }

    #[test]
    fn a_live_tick_reloads_only_while_live() {
        let f = Arc::new(Fake::default());
        f.pages(SPACE, vec![page(vec![], None)]);
        let ctl = controller(&f, SPACE);
        ctl.live_tick();
        assert!(f.requested().is_empty());
        ctl.update(|s| s.live = true);
        ctl.live_tick();
        assert_eq!(f.requested().len(), 1);
    }

    #[test]
    fn a_live_tick_prepends_only_the_new_events_and_keeps_the_pages_and_cursor() {
        let f = Arc::new(Fake::default());
        let first = page(
            vec![
                space_event("e1", "2026-12-04T10:00:00.000Z"),
                space_event("e2", "2026-12-04T09:00:00.000Z"),
            ],
            Some("c2"),
        );
        // The server's `after` is inclusive, so the newest loaded event (e1) comes back too.
        let live = page(
            vec![
                space_event("e0", "2026-12-04T10:30:00.000Z"),
                space_event("e1", "2026-12-04T10:00:00.000Z"),
            ],
            None,
        );
        f.pages(SPACE, vec![first, live]);
        let ctl = controller(&f, SPACE);
        ctl.set_filter(AuditFilter::default());
        ctl.update(|s| s.live = true);
        ctl.live_tick();

        assert_eq!(
            f.requested().last().unwrap(),
            "/v1/admin/audit?after=2026-12-04T10%3A00%3A00.000Z&limit=50"
        );
        let view = ctl.view();
        let ids: Vec<&str> = view.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["e0", "e1", "e2"]);
        assert!(view.has_more, "the cursor of the loaded pages is kept");
    }

    #[test]
    fn the_retention_field_takes_days_or_blank() {
        assert_eq!(parse_retention_days(""), Ok(None));
        assert_eq!(parse_retention_days(" 30 "), Ok(Some(30)));
        assert!(parse_retention_days("0").is_err());
        assert!(parse_retention_days("a month").is_err());
    }
}
