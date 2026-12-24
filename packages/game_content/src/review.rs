//! What a release changes, for the person who approves it.

use crate::check::{case_of, each_value, elements, item_mark, members, number_text, uuid_of};
use crate::{FieldDef, FieldKind, Mark, Record, Release, Repeat, SOURCE_LANGUAGE, Text, TypeDef};
use serde_json::Value;
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    New,
    Changed,
    Retired,
    /// It was retired, and isn't any more.
    Returned,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldChange {
    pub label: String,
    /// As people read it. Empty when there was no value.
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub kind: ChangeKind,
    pub fields: Vec<FieldChange>,
    /// The labels of values that were internal or not listed, and become public.
    pub now_public: Vec<String>,
}

impl Release {
    /// A record's English name, or its key when it has none.
    pub fn name_of(&self, record: &Record) -> String {
        self.type_by_id(record.type_id)
            .and_then(|ty| ty.field("display_name"))
            .and_then(|f| Text::from_value(record.values.get(&f.id)?))
            .and_then(|t| t.get(SOURCE_LANGUAGE).map(str::to_string))
            .unwrap_or_else(|| record.key.clone())
    }

    /// A value as people read it: the label of an option and the name of a record, not their ids. A list or table has a line
    /// for each of its values.
    pub fn shown(&self, field: &FieldDef, value: &Value) -> String {
        let lines: Vec<String> = match field.repeat {
            None => return self.shown_one(field, value),
            Some(Repeat::Table) => {
                let from = field.levels.map_or(0, |l| l.from as usize);
                let rows = elements(value).iter().enumerate();
                rows.map(|(n, row)| format!("{}: {}", from + n, self.shown_one(field, row)))
                    .collect()
            }
            Some(_) => elements(value)
                .iter()
                .map(|item| self.shown_item(field, item))
                .collect(),
        };
        lines.join("\n")
    }

    /// One item of a list as people read it.
    fn shown_item(&self, field: &FieldDef, item: &Value) -> String {
        let mut out = self.shown_one(field, &item["value"]);
        if item.get("retired").is_some() {
            out.push_str(" (retired)");
        }
        if let Some(hidden) = item_mark(item) {
            out = format!("{out} ({})", mark(Some(hidden)).to_lowercase());
        }
        out
    }

    fn shown_one(&self, field: &FieldDef, value: &Value) -> String {
        let id = uuid_of(value);
        match field.kind {
            _ if value.is_null() => Some(String::new()),
            FieldKind::Enum => field
                .options
                .iter()
                .find(|o| Some(o.id) == id)
                .map(|o| o.label.clone()),
            FieldKind::Ref => id
                .and_then(|id| self.records.get(&id))
                .map(|r| self.name_of(r)),
            FieldKind::Item => {
                let (record, item) = match uuid_of(&value["record"]) {
                    Some(record) => (self.records.get(&record), uuid_of(&value["item"])),
                    None => (None, id),
                };
                let place = record.map(|r| format!("{}, ", self.name_of(r)));
                item.map(|item| format!("{}item {item}", place.unwrap_or_default()))
            }
            FieldKind::Struct | FieldKind::Variant => {
                let case = case_of(&self.types, field, value).map(|c| c.label.clone());
                let parts: Vec<String> = members(&self.types, field, value)
                    .into_iter()
                    .map(|(member, value)| {
                        let shown = self.shown(member, value).replace('\n', ", ");
                        format!("{} {shown}", member.label)
                    })
                    .collect();
                let parts = parts.join("; ");
                Some(match case {
                    Some(case) if parts.is_empty() => case,
                    Some(case) => format!("{case}: {parts}"),
                    None => parts,
                })
            }
            _ if field.is_number() => value.as_i64().map(|n| number_text(field, n)),
            FieldKind::Boolean => value
                .as_bool()
                .map(|yes| if yes { "Yes" } else { "No" }.to_string()),
            _ if field.translated => Text::from_value(value).map(|text| {
                let lines: Vec<String> = text
                    .text
                    .iter()
                    .map(|(language, words)| {
                        if language == SOURCE_LANGUAGE {
                            words.clone()
                        } else {
                            format!("{language}: {words}")
                        }
                    })
                    .collect();
                lines.join("\n")
            }),
            _ => value.as_str().map(str::to_string),
        }
        .unwrap_or_else(|| value.to_string())
    }

    /// Every single value in a record, with its field and the field of the record it is in.
    fn each<'a>(&'a self, record: &'a Record, f: &mut dyn FnMut(&'a FieldDef, &FieldDef, &Value)) {
        let fields = self.type_by_id(record.type_id).into_iter();
        for field in fields.flat_map(|t| &t.fields) {
            if let Some(value) = record.values.get(&field.id) {
                each_value(&self.types, field, value, &mut |inner, value| {
                    f(field, inner, value)
                });
            }
        }
    }

    /// Every record that a record points to, with the field it does so in.
    fn links<'a>(&'a self, record: &'a Record) -> Vec<(&'a FieldDef, Uuid)> {
        let mut out = Vec::new();
        self.each(record, &mut |field, inner, value| {
            out.extend(match inner.kind {
                FieldKind::Ref => uuid_of(value).map(|id| (field, id)),
                FieldKind::Item => uuid_of(&value["record"]).map(|id| (field, id)),
                _ => None,
            });
        });
        out
    }

    /// The records that a record points to.
    pub fn points_to(&self, record: &Record) -> BTreeSet<Uuid> {
        self.links(record).into_iter().map(|(_, id)| id).collect()
    }

    /// Where a record is used: every record that points to it, with the label of the field.
    pub fn used_by(&self, id: Uuid) -> Vec<(&Record, &str)> {
        let mut out = Vec::new();
        for record in self.records.values() {
            let mut fields: Vec<&str> = self
                .links(record)
                .into_iter()
                .filter(|(_, to)| *to == id)
                .map(|(field, _)| field.label.as_str())
                .collect();
            fields.dedup();
            out.extend(fields.into_iter().map(|label| (record, label)));
        }
        out
    }

    /// How many of a record's texts have no translation in `language`, and how many have one that must be checked, because
    /// the English changed. Internal texts need none.
    pub fn to_translate(&self, record: &Record, language: &str) -> (usize, usize) {
        let (mut missing, mut check) = (0, 0);
        self.each(record, &mut |field, inner, value| {
            if !inner.translated || record.mark_of(field.id) == Some(Mark::Internal) {
                return;
            }
            let Some(text) = Text::from_value(value) else {
                return;
            };
            if text.get(SOURCE_LANGUAGE).is_none() {
            } else if text.get(language).is_none() {
                missing += 1;
            } else if text.check.iter().any(|l| l == language) {
                check += 1;
            }
        });
        (missing, check)
    }
}

/// How one record changes. None when it stays the same. `before` and `after` are the releases on each side, which give the
/// names of the records it points to.
pub fn change(before: &Release, after: &Release, id: Uuid) -> Option<Change> {
    let next = after.records.get(&id)?;
    let old = before.records.get(&id);
    if old == Some(next) {
        return None;
    }
    let kind = match old {
        None => ChangeKind::New,
        Some(old) if next.retired && !old.retired => ChangeKind::Retired,
        Some(old) if !next.retired && old.retired => ChangeKind::Returned,
        Some(_) => ChangeKind::Changed,
    };
    let mut out = Change {
        id,
        key: next.key.clone(),
        name: after.name_of(next),
        kind,
        fields: Vec::new(),
        now_public: Vec::new(),
    };
    let mut row = |label: &str, before: String, after: String| {
        if before != after {
            out.fields.push(FieldChange {
                label: label.into(),
                before,
                after,
            });
        }
    };
    let old_key = old.map(|o| o.key.clone()).unwrap_or_default();
    if old.is_some() {
        row("Key", old_key, next.key.clone());
        row(
            "Used by code",
            yes(old.is_some_and(|o| o.used_by_code)),
            yes(next.used_by_code),
        );
    }
    row("Shown to", mark(old.and_then(|o| o.mark)), mark(next.mark));
    let new_type = after.type_by_id(next.type_id);
    let old_type = old.and_then(|o| before.type_by_id(o.type_id));
    for field in fields(old_type, new_type) {
        let old_value = old_type
            .and_then(|t| t.field_by_id(field.id))
            .zip(old.and_then(|o| o.values.get(&field.id)));
        if let Some((old_field, old_value)) = old_value
            && let Some(value) = next.values.get(&field.id)
            && field.is_list()
            && old_field.is_list()
        {
            let (old, new) = (elements(old_value), elements(value));
            let same = |a: &Value, b: &Value| a["id"] == b["id"];
            for (n, item) in new.iter().enumerate() {
                let was = old.iter().find(|o| same(o, item));
                let was = was.map(|o| before.shown_item(old_field, o));
                let is = after.shown_item(field, item);
                row(
                    &format!("{}, item {}", field.label, n + 1),
                    was.unwrap_or_default(),
                    is,
                );
            }
            for gone in old.iter().filter(|o| !new.iter().any(|i| same(o, i))) {
                let was = before.shown_item(old_field, gone);
                row(&format!("{}, removed", field.label), was, String::new());
            }
            let order = |items: &[Value], others: &[Value]| -> Vec<Value> {
                let kept = items.iter().filter(|i| others.iter().any(|o| same(o, i)));
                kept.map(|i| i["id"].clone()).collect()
            };
            if order(old, new) != order(new, old) {
                row(&field.label, String::new(), "In another order".into());
            }
        }
        let was = old_value
            .map(|(f, v)| before.shown(f, v))
            .unwrap_or_default();
        let is = next
            .values
            .get(&field.id)
            .map(|v| after.shown(field, v))
            .unwrap_or_default();
        let hidden = |r: &Record| r.marks.get(&field.id).copied();
        let listed = field.is_list() && old_value.is_some_and(|(f, _)| f.is_list());
        if !listed || is.is_empty() {
            row(&field.label, was, is.clone());
        }
        row(
            &format!("{}, shown to", field.label),
            mark(old.and_then(hidden)),
            mark(hidden(next)),
        );
        if let Some(old) = old
            && !is.is_empty()
            && old.mark_of(field.id).is_some()
            && next.mark_of(field.id).is_none()
        {
            out.now_public.push(field.label.clone());
        }
    }
    Some(out)
}

/// The fields of the new type, then those only the old one had.
fn fields<'a>(old: Option<&'a TypeDef>, new: Option<&'a TypeDef>) -> Vec<&'a FieldDef> {
    let mut all: Vec<&FieldDef> = new.iter().flat_map(|t| &t.fields).collect();
    for field in old.iter().flat_map(|t| &t.fields) {
        if !all.iter().any(|f| f.id == field.id) {
            all.push(field);
        }
    }
    all
}

fn yes(value: bool) -> String {
    if value { "Yes" } else { "No" }.into()
}

fn mark(mark: Option<Mark>) -> String {
    match mark {
        None => "Everyone",
        Some(Mark::NotListed) => "Everyone, not listed",
        Some(Mark::Internal) => "Staff only",
    }
    .into()
}

/// Every record that changes, by key. `before` is empty for the first release.
pub fn changes(before: Option<&Release>, after: &Release) -> Vec<Change> {
    let empty = Release::default();
    let before = before.unwrap_or(&empty);
    let mut out: Vec<Change> = after
        .records
        .keys()
        .filter_map(|id| change(before, after, *id))
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The names of the types that are new, changed or gone.
pub fn changed_types(before: Option<&Release>, after: &Release) -> Vec<String> {
    let old: &[TypeDef] = before.map_or(&[], |b| &b.types);
    let mut out: Vec<String> = after
        .types
        .iter()
        .filter(|t| !old.contains(t))
        .map(|t| t.name.clone())
        .collect();
    out.extend(
        old.iter()
            .filter(|t| after.type_by_id(t.id).is_none())
            .map(|t| t.name.clone()),
    );
    out
}
