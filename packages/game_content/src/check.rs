//! The checks a release must pass before it can be approved.

use crate::record::{Mark, Record, Text};
use crate::types::{Class, FieldDef, FieldKind, Need, Repeat, TypeDef, is_key, type_problems};
use crate::{MAX_INTEGER, Release, SOURCE_LANGUAGE};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    /// The release can't go out.
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub severity: Severity,
    /// The record, or the type when a type itself is wrong.
    pub subject: Option<Uuid>,
    pub field: Option<Uuid>,
    /// A sentence that names the record by its key.
    pub text: String,
}

/// How many parts can sit inside each other.
const MAX_DEPTH: usize = 8;

/// Every problem in `release`. `live` is what players have now: records in it can't disappear, and a translation that is
/// already missing there only warns.
pub fn check(release: &Release, live: Option<&Release>) -> Vec<Problem> {
    let mut out: Vec<Problem> = type_problems(&release.types)
        .into_iter()
        .map(|(subject, text)| Problem {
            severity: Severity::Error,
            subject,
            field: None,
            text,
        })
        .collect();
    let mut keys: BTreeMap<&str, Uuid> = BTreeMap::new();
    let mut codes: BTreeMap<u32, &str> = BTreeMap::new();
    let mut settings: BTreeSet<Uuid> = BTreeSet::new();
    for (id, record) in &release.records {
        let mut say = |field: Option<&FieldDef>, severity, text: String| {
            let place = field.map_or(record.key.clone(), |f| {
                format!("{}, {}", record.key, f.label)
            });
            out.push(Problem {
                severity,
                subject: Some(*id),
                field: field.map(|f| f.id),
                text: format!("{place}: {text}"),
            });
        };
        if *id != record.id {
            say(None, Severity::Error, "it is filed under another id".into());
        }
        if keys.insert(&record.key, *id).is_some() {
            say(None, Severity::Error, "another record has this key".into());
        }
        let Some(ty) = release.type_by_id(record.type_id).filter(|t| !t.is_shape()) else {
            say(None, Severity::Error, "its type doesn't exist".into());
            continue;
        };
        if ty.class == Class::Settings && !settings.insert(ty.id) {
            let text = format!("there is already a record of {}", ty.label);
            say(None, Severity::Error, text);
        }
        if !is_key(&record.key) || !record.key.starts_with(&format!("{}.", ty.key)) {
            let text = format!(
                "the key must start with \"{}.\" and use lowercase words",
                ty.key
            );
            say(None, Severity::Error, text);
        }
        match (ty.codes, record.code) {
            (Some(range), Some(code)) => {
                if !(range.from..=range.to).contains(&code) {
                    say(
                        None,
                        Severity::Error,
                        format!("#{code} isn't a code for {}", ty.plural),
                    );
                }
                if let Some(other) = codes.insert(code, &record.key) {
                    say(
                        None,
                        Severity::Error,
                        format!("#{code} already belongs to {other}"),
                    );
                }
            }
            (Some(_), None) => say(None, Severity::Error, "it has no player code".into()),
            (None, Some(_)) => say(
                None,
                Severity::Error,
                format!("{} have no player codes", ty.plural),
            ),
            (None, None) => {}
        }
        for field in &ty.fields {
            let value = record.values.get(&field.id).or(field.default.as_ref());
            let mark = record.mark_of(field.id);
            if mark == Some(Mark::Internal) && field.needed(Need::Client) && value.is_some() {
                say(
                    Some(field),
                    Severity::Error,
                    "the game client needs this, so it can't be internal. Mark it not listed instead"
                        .into(),
                );
            }
            let Some(value) = value.filter(|v| !v.is_null()) else {
                if field.required {
                    say(Some(field), Severity::Error, "it needs a value".into());
                }
                continue;
            };
            if let Err(text) = value_fits(&release.types, field, value) {
                say(Some(field), Severity::Error, text);
                continue;
            }
            let before = live.and_then(|live| {
                let old = live.records.get(id)?;
                old.values.get(&field.id).or(field.default.as_ref())
            });
            let mut inside = Inside {
                release,
                live,
                record,
                needed_by_client: field.needed(Need::Client),
                found: Vec::new(),
            };
            inside.values(field, value, before, mark, "");
            for (severity, text) in inside.found {
                say(Some(field), severity, text);
            }
        }
    }
    for (id, record) in live.iter().flat_map(|l| &l.records) {
        if !release.records.contains_key(id) {
            out.push(Problem {
                severity: Severity::Error,
                subject: Some(*id),
                field: None,
                text: format!(
                    "{}: it has been live, so it can be retired but not removed",
                    record.key
                ),
            });
        }
    }
    out
}

/// The checks of one value that need the rest of the release, with the values inside it.
struct Inside<'a> {
    release: &'a Release,
    live: Option<&'a Release>,
    record: &'a Record,
    needed_by_client: bool,
    found: Vec<(Severity, String)>,
}

impl Inside<'_> {
    fn error(&mut self, path: &str, text: &str) {
        self.found.push((Severity::Error, format!("{path}{text}")));
    }

    /// Everything a field holds. `old` is what is live.
    fn values(
        &mut self,
        field: &FieldDef,
        value: &Value,
        old: Option<&Value>,
        mark: Option<Mark>,
        path: &str,
    ) {
        let old_items = || old.and_then(Value::as_array).into_iter().flatten();
        match field.repeat {
            None => self.one(field, value, old, mark, path),
            Some(Repeat::Table) => {
                let from = field.levels.map_or(0, |l| l.from as usize);
                for (n, value) in elements(value).iter().enumerate() {
                    let path = format!("{path}level {}, ", from + n);
                    self.one(field, value, old_items().nth(n), mark, &path);
                }
            }
            Some(Repeat::List | Repeat::KeptList) => {
                for (n, item) in elements(value).iter().enumerate() {
                    let path = format!("{path}item {}, ", n + 1);
                    let mark = narrower(mark, item_mark(item));
                    if self.needed_by_client && item_mark(item) == Some(Mark::Internal) {
                        self.error(
                            &path,
                            "the game client needs this, so it can't be internal. Mark it not listed instead",
                        );
                    }
                    let old = old_items().find(|o| o["id"] == item["id"]);
                    self.one(field, &item["value"], old.map(|o| &o["value"]), mark, &path);
                }
                if field.repeat == Some(Repeat::KeptList) {
                    for (n, old) in old_items().enumerate() {
                        if !elements(value).iter().any(|item| item["id"] == old["id"]) {
                            let text = format!(
                                "item {} has been live, so it can be retired but not removed",
                                n + 1
                            );
                            self.error(path, &text);
                        }
                    }
                }
            }
        }
    }

    fn one(
        &mut self,
        field: &FieldDef,
        value: &Value,
        old: Option<&Value>,
        mark: Option<Mark>,
        path: &str,
    ) {
        match field.kind {
            FieldKind::Struct | FieldKind::Variant => {
                let old = old.map(|old| members(&self.release.types, field, old));
                for (member, value) in members(&self.release.types, field, value) {
                    let old = old
                        .iter()
                        .flatten()
                        .find(|(m, _)| m.id == member.id)
                        .map(|(_, v)| *v);
                    let path = format!("{path}{}: ", member.label);
                    self.values(member, value, old, mark, &path);
                }
            }
            FieldKind::Ref => {
                if let Err(text) = reference_fits(self.release, self.record, field, value, mark) {
                    self.error(path, &text);
                }
            }
            FieldKind::Item => {
                if let Err(text) = item_fits(self.release, self.record, field, value, mark) {
                    self.error(path, &text);
                }
            }
            _ if field.translated && mark != Some(Mark::Internal) => {
                for (language, reason) in translation_gaps(field, value, &self.release.languages) {
                    let known = old == Some(value)
                        && self
                            .live
                            .is_some_and(|live| live.languages.contains(&language));
                    let severity = if known {
                        Severity::Warning
                    } else {
                        Severity::Error
                    };
                    self.found.push((severity, format!("{path}{reason}")));
                }
            }
            _ => {}
        }
    }
}

/// Internal wins over not listed.
fn narrower(a: Option<Mark>, b: Option<Mark>) -> Option<Mark> {
    match (a, b) {
        (Some(Mark::Internal), _) | (_, Some(Mark::Internal)) => Some(Mark::Internal),
        (a, b) => a.or(b),
    }
}

/// The items of a list or the rows of a table.
pub fn elements(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// The mark on one list item.
pub(crate) fn item_mark(item: &Value) -> Option<Mark> {
    serde_json::from_value(item.get("mark")?.clone()).ok()
}

/// The case a variant value has.
pub fn case_of<'a>(
    types: &'a [TypeDef],
    field: &FieldDef,
    value: &Value,
) -> Option<&'a crate::CaseDef> {
    let id = uuid_of(value.get("case")?)?;
    field.shape_in(types)?.cases.iter().find(|c| c.id == id)
}

/// The fields of a struct or variant value that have a value or a default.
pub(crate) fn members<'a>(
    types: &'a [TypeDef],
    field: &FieldDef,
    value: &'a Value,
) -> Vec<(&'a FieldDef, &'a Value)> {
    let (fields, values) = match field.kind {
        FieldKind::Variant => {
            let case = case_of(types, field, value);
            (case.map(|c| c.fields.as_slice()), &value["values"])
        }
        _ => (field.shape_in(types).map(|s| s.fields.as_slice()), value),
    };
    fields
        .unwrap_or_default()
        .iter()
        .filter_map(|f| {
            let value = values.get(f.id.to_string()).or(f.default.as_ref())?;
            (!value.is_null()).then_some((f, value))
        })
        .collect()
}

/// Calls `visit` with every single value in `value`, however deep, and the field it is for.
pub(crate) fn each_value<'a>(
    types: &'a [TypeDef],
    field: &'a FieldDef,
    value: &'a Value,
    visit: &mut dyn FnMut(&'a FieldDef, &'a Value),
) {
    let mut one = |value: &'a Value| {
        if field.is_shape() {
            for (member, value) in members(types, field, value) {
                each_value(types, member, value, visit);
            }
        } else {
            visit(field, value);
        }
    };
    match field.repeat {
        None => one(value),
        Some(Repeat::Table) => elements(value).iter().for_each(one),
        Some(_) => elements(value).iter().for_each(|item| one(&item["value"])),
    }
}

/// Whether a value has the right form and stays within its field's limits. The error continues a sentence about it.
pub(crate) fn value_fits(types: &[TypeDef], field: &FieldDef, value: &Value) -> Result<(), String> {
    fits(types, field, value, 0)
}

fn fits(types: &[TypeDef], field: &FieldDef, value: &Value, depth: usize) -> Result<(), String> {
    let Some(repeat) = field.repeat else {
        return one_fits(types, field, value, depth);
    };
    let rows = value
        .as_array()
        .ok_or_else(|| "must be a list".to_string())?;
    if repeat == Repeat::Table {
        let levels = field.levels.ok_or("has no levels")?;
        if rows.len() != levels.count() {
            return Err(format!(
                "must have a value for each level from {} to {}",
                levels.from, levels.to
            ));
        }
        for (n, row) in rows.iter().enumerate() {
            one_fits(types, field, row, depth)
                .map_err(|e| format!("level {}: {e}", levels.from as usize + n))?;
        }
        return Ok(());
    }
    if let Some(most) = field.max_items
        && rows.len() > most as usize
    {
        return Err(format!("must have at most {most} items"));
    }
    let mut ids = BTreeSet::new();
    for (n, item) in rows.iter().enumerate() {
        let at = |text: &str| format!("item {}: {text}", n + 1);
        let keys = item.as_object().ok_or_else(|| at("must be an item"))?;
        let id = item.get("id").and_then(uuid_of);
        if !id.is_some_and(|id| ids.insert(id)) {
            return Err(at("needs an id of its own"));
        }
        let known = |k: &String| matches!(k.as_str(), "id" | "value" | "retired" | "mark");
        if !keys.contains_key("value") || !keys.keys().all(known) {
            return Err(at("must be an item"));
        }
        if keys.contains_key("mark") && item_mark(item).is_none() {
            return Err(at("has an unknown mark"));
        }
        if (keys.contains_key("mark") || keys.contains_key("retired")) && !field.is_shape() {
            return Err(at("can't be marked or retired by itself"));
        }
        if keys
            .get("retired")
            .is_some_and(|r| r != &Value::Bool(true) || repeat != Repeat::KeptList)
        {
            return Err(at("can't be retired"));
        }
        one_fits(types, field, &item["value"], depth).map_err(|e| at(&e))?;
    }
    Ok(())
}

fn one_fits(
    types: &[TypeDef],
    field: &FieldDef,
    value: &Value,
    depth: usize,
) -> Result<(), String> {
    let string = || value.as_str().ok_or_else(|| "must be text".to_string());
    match field.kind {
        FieldKind::Text | FieldKind::RichText => {
            let texts: Vec<String> = if field.translated {
                let text = Text::from_value(value)
                    .ok_or_else(|| "must have a text for each language".to_string())?;
                text.text.into_values().collect()
            } else {
                vec![string()?.to_string()]
            };
            for text in texts {
                if field.kind == FieldKind::Text && text.contains(['\n', '\r']) {
                    return Err("must be one line".into());
                }
                if let Some(most) = field.max_length
                    && text.chars().count() > most as usize
                {
                    return Err(format!("must have at most {most} characters"));
                }
                if field.translated {
                    tokens_fit(field, &text)?;
                }
            }
        }
        FieldKind::Integer | FieldKind::Decimal | FieldKind::Percent | FieldKind::Duration => {
            let number = value
                .as_i64()
                .filter(|n| (-MAX_INTEGER..=MAX_INTEGER).contains(n))
                .ok_or_else(|| match places_of(field) {
                    0 => "must be a whole number".to_string(),
                    1 => "must be a number with at most 1 decimal place".to_string(),
                    n => format!("must be a number with at most {n} decimal places"),
                })?;
            if let Some(low) = field.min
                && number < low
            {
                return Err(format!("must be at least {}", number_text(field, low)));
            }
            if let Some(high) = field.max
                && number > high
            {
                return Err(format!("must be at most {}", number_text(field, high)));
            }
        }
        FieldKind::DateTime => {
            if !is_moment(string()?) {
                return Err("must be a moment such as 2026-12-24T10:00:00Z".into());
            }
        }
        FieldKind::Boolean => {
            value
                .as_bool()
                .ok_or_else(|| "must be yes or no".to_string())?;
        }
        FieldKind::Enum => {
            let id = uuid_of(value).ok_or_else(|| "must be one of the options".to_string())?;
            if !field.options.iter().any(|o| o.id == id) {
                return Err("must be one of the options".into());
            }
        }
        FieldKind::Colour => {
            let colour = string()?;
            let hex = colour.strip_prefix('#').unwrap_or_default();
            if hex.len() != 6 || !is_lower_hex(hex) {
                return Err("must be a colour such as #c0a062".into());
            }
        }
        FieldKind::Image => {
            let hash = string()?;
            if hash.len() != 64 || !is_lower_hex(hash) {
                return Err("must be an uploaded image".into());
            }
        }
        FieldKind::Ref => {
            uuid_of(value).ok_or_else(|| "must be a record".to_string())?;
        }
        FieldKind::Item => {
            let (item, record) = if field.to.is_empty() {
                (uuid_of(value), true)
            } else {
                let record = value.get("record").and_then(uuid_of).is_some();
                (value.get("item").and_then(uuid_of), record)
            };
            if item.is_none() || !record {
                return Err("must be an item of a list".into());
            }
        }
        FieldKind::Struct | FieldKind::Variant => {
            if depth == MAX_DEPTH {
                return Err(format!("has more than {MAX_DEPTH} parts inside each other"));
            }
            let shape = field.shape_in(types).ok_or("has no shape")?;
            let (fields, values) = if field.kind == FieldKind::Variant {
                let case = case_of(types, field, value).ok_or("must be one of its cases")?;
                (&case.fields, value.get("values").ok_or("has no values")?)
            } else {
                (&shape.fields, value)
            };
            let values = values.as_object().ok_or("must have named values")?;
            for member in fields {
                let value = values
                    .get(&member.id.to_string())
                    .or(member.default.as_ref())
                    .filter(|v| !v.is_null());
                match value {
                    Some(value) => fits(types, member, value, depth + 1)
                        .map_err(|e| format!("{}: {e}", member.label))?,
                    None if member.required => {
                        return Err(format!("{}: it needs a value", member.label));
                    }
                    None => {}
                }
            }
        }
    }
    Ok(())
}

/// How many decimal places a stored number has.
fn places_of(field: &FieldDef) -> usize {
    match field.kind {
        FieldKind::Decimal | FieldKind::Percent => field.places.unwrap_or(0) as usize,
        FieldKind::Duration => 3,
        _ => 0,
    }
}

/// A stored number as people read it, such as `12.5%` for 125 in a percent with one decimal place.
pub(crate) fn number_text(field: &FieldDef, number: i64) -> String {
    let mut out = number_digits(field, number);
    match field.kind {
        FieldKind::Percent => out.push('%'),
        FieldKind::Duration => out.push_str(" seconds"),
        _ => {}
    }
    out
}

/// A stored number as people type it, without its unit. A duration is in seconds.
pub fn number_digits(field: &FieldDef, number: i64) -> String {
    let places = places_of(field);
    let unit = 10_u64.pow(places as u32);
    let (whole, part) = (number.unsigned_abs() / unit, number.unsigned_abs() % unit);
    let sign = if number < 0 { "-" } else { "" };
    let mut out = format!("{sign}{whole}");
    if part > 0 {
        let digits = format!("{part:0places$}");
        out.push('.');
        out.push_str(digits.trim_end_matches('0'));
    }
    out
}

/// The stored form of a number people typed, the opposite of [`number_digits`]. None when it isn't a number, or has more
/// decimal places than the field.
pub fn number_typed(field: &FieldDef, typed: &str) -> Option<i64> {
    let places = places_of(field);
    let typed = typed.trim();
    let (sign, digits) = match typed.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, typed),
    };
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let part = part.trim_end_matches('0');
    let plain = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || !plain(whole) || !plain(part) || part.len() > places {
        return None;
    }
    let steps: i64 = format!("{whole}{part:0<places$}").parse().ok()?;
    Some(sign * steps)
}

/// Every `{name}` in a text, up to its `}`. Unreal writes plurals as `{count}|plural(one=ore,other=ores)`, and a backtick
/// before a brace makes it a plain one.
fn tokens_fit(field: &FieldDef, text: &str) -> Result<(), String> {
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        let escaped = rest[..at].ends_with('`');
        rest = &rest[at + 1..];
        if escaped {
            continue;
        }
        let end = rest.find('}').ok_or("has a { without a }")?;
        let name = &rest[..end];
        if !field.tokens.iter().any(|t| t.name == name) {
            return Err(format!("has {{{name}}}, which this text can't fill in"));
        }
        rest = &rest[end + 1..];
    }
    Ok(())
}

/// Whether a text is a real moment written as `2026-12-24T10:00:00Z`.
fn is_moment(text: &str) -> bool {
    let form = b"0000-00-00T00:00:00Z";
    let bytes = text.as_bytes();
    if bytes.len() != form.len()
        || !bytes.iter().zip(form).all(|(b, f)| match f {
            b'0' => b.is_ascii_digit(),
            _ => b == f,
        })
    {
        return false;
    }
    let number = |from: usize, to: usize| text[from..to].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    year > 0
        && (1..=days).contains(&day)
        && number(11, 13) < 24
        && number(14, 16) < 60
        && number(17, 19) < 60
}

pub(crate) fn uuid_of(value: &Value) -> Option<Uuid> {
    value.as_str().and_then(|s| Uuid::parse_str(s).ok())
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn reference_fits(
    release: &Release,
    record: &Record,
    field: &FieldDef,
    value: &Value,
    mark: Option<Mark>,
) -> Result<(), String> {
    let target = uuid_of(value)
        .and_then(|id| release.records.get(&id))
        .ok_or_else(|| "it points to a record that doesn't exist".to_string())?;
    let ty = release.type_by_id(target.type_id);
    if !ty.is_some_and(|t| field.to.contains(&t.name)) {
        return Err(format!("it can't point to {}", target.key));
    }
    if target.retired && !record.retired {
        return Err(format!("it points to {}, which is retired", target.key));
    }
    if target.mark == Some(Mark::Internal) && mark != Some(Mark::Internal) {
        return Err(format!("it points to {}, which is internal", target.key));
    }
    if let Some(within) = &field.within
        && !sits_under(release, target, within)
    {
        return Err(format!("{} isn't part of {within}", target.key));
    }
    if target.id == record.id || (is_parent(field) && has_loop(release, record)) {
        return Err("it leads back to itself".into());
    }
    Ok(())
}

/// Whether a link to a list item finds it. A local one looks in its own record.
fn item_fits(
    release: &Release,
    record: &Record,
    field: &FieldDef,
    value: &Value,
    mark: Option<Mark>,
) -> Result<(), String> {
    let (target, item) = if field.to.is_empty() {
        (record, uuid_of(value))
    } else {
        reference_fits(release, record, field, &value["record"], mark)?;
        let id = uuid_of(&value["record"]).unwrap_or_default();
        let target = release.records.get(&id).unwrap_or(record);
        (target, value.get("item").and_then(uuid_of))
    };
    let name = field.items_of.as_deref().unwrap_or_default();
    let list = release
        .type_by_id(target.type_id)
        .and_then(|t| t.field(name))
        .filter(|f| f.is_list())
        .ok_or_else(|| format!("{} has no list named {name}", target.key))?;
    let found = target
        .values
        .get(&list.id)
        .map_or(&[][..], elements)
        .iter()
        .find(|i| i.get("id").and_then(uuid_of) == item)
        .ok_or_else(|| "it points to an item that doesn't exist".to_string())?;
    if found.get("retired").is_some() && !record.retired {
        return Err("it points to an item that is retired".into());
    }
    if item_mark(found) == Some(Mark::Internal) && mark != Some(Mark::Internal) {
        return Err("it points to an item that is internal".into());
    }
    Ok(())
}

impl Release {
    /// The records a reference field may point to: of the right types, inside the right branch and not retired.
    pub fn allowed_targets<'a>(&'a self, field: &'a FieldDef) -> impl Iterator<Item = &'a Record> {
        self.records.values().filter(|record| {
            let ty = self.type_by_id(record.type_id);
            ty.is_some_and(|t| field.to.contains(&t.name))
                && !record.retired
                && field
                    .within
                    .as_ref()
                    .is_none_or(|key| sits_under(self, record, key))
        })
    }
}

fn is_parent(field: &FieldDef) -> bool {
    field.name == "parent"
}

fn parent_of<'a>(release: &'a Release, record: &Record) -> Option<&'a Record> {
    let field = release.type_by_id(record.type_id)?.field("parent")?;
    let id = uuid_of(record.values.get(&field.id)?)?;
    release.records.get(&id)
}

/// `record` and the records above it, stopping where a chain would repeat.
fn chain<'a>(release: &'a Release, record: &'a Record) -> (Vec<&'a Record>, bool) {
    let mut seen = vec![record];
    let mut at = record;
    while let Some(parent) = parent_of(release, at) {
        if seen.iter().any(|r| r.id == parent.id) {
            return (seen, true);
        }
        seen.push(parent);
        at = parent;
    }
    (seen, false)
}

fn has_loop(release: &Release, record: &Record) -> bool {
    chain(release, record).1
}

fn sits_under(release: &Release, record: &Record, key: &str) -> bool {
    chain(release, record).0.iter().any(|r| r.key == key)
}

/// The languages whose text is missing or must be looked at again, with the sentence for each.
fn translation_gaps(
    field: &FieldDef,
    value: &Value,
    languages: &[String],
) -> Vec<(String, String)> {
    let Some(text) = Text::from_value(value) else {
        return Vec::new();
    };
    if text.get(SOURCE_LANGUAGE).is_none() {
        // A text with translations but no English has lost its source. An empty optional text has nothing to translate.
        let translated = text.text.keys().any(|l| text.get(l).is_some());
        return if field.required || translated {
            vec![(SOURCE_LANGUAGE.into(), "it has no English text".into())]
        } else {
            Vec::new()
        };
    }
    languages
        .iter()
        .filter(|l| *l != SOURCE_LANGUAGE)
        .filter_map(|language| {
            let reason = if text.get(language).is_none() {
                "isn't translated yet"
            } else if text.check.contains(language) {
                "needs checking, because the English changed"
            } else {
                return None;
            };
            Some((language.clone(), format!("the {language} text {reason}")))
        })
        .collect()
}

/// The value a record has for a field, or the field's default.
pub(crate) fn value_of<'a>(record: &'a Record, field: &'a FieldDef) -> Option<&'a Value> {
    record
        .values
        .get(&field.id)
        .or(field.default.as_ref())
        .filter(|v| !v.is_null())
}
