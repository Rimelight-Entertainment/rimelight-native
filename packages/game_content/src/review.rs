//! What a release changes, for the person who approves it.

use crate::check::{
    Translated, block_limit, case_of, each_block, each_link, each_value, elements, item_mark,
    item_roles, members, number_text, translated, uuid_of, value_of,
};
use crate::compile::{in_one, languages, seen};
use crate::{
    Better, Class, FieldDef, FieldKind, Mark, Need, Record, Release, Repeat, Roles,
    SOURCE_LANGUAGE, Text, TypeDef,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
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

/// A record as players see it, in one language.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    pub name: String,
    /// The label of its type.
    pub kind: String,
    pub retired: bool,
    /// The hash of its picture.
    pub image: Option<String>,
    /// The texts that belong to its name, such as a description.
    pub intro: Vec<String>,
    /// Its facts, as (label, value), under the name of their group.
    pub sections: Vec<(String, Vec<(String, String)>)>,
    /// The blocks of its page.
    pub text: Vec<String>,
}

/// Goes around the id of a record that a text of [`Release::linked`] names.
const EDGE: char = '\u{e000}';

/// A text of [`Release::linked`] as a list of strings, with what `link` makes of the records it names between them.
pub(crate) fn words(text: &str, link: &dyn Fn(&str) -> Value) -> Value {
    let parts = text.split(EDGE).enumerate();
    parts
        .filter(|(_, part)| !part.is_empty())
        .map(|(n, part)| match n % 2 {
            0 => json!(part),
            _ => link(part),
        })
        .collect()
}

/// Adds facts to the section with this name.
fn add(
    sections: &mut Vec<(String, Vec<(String, String)>)>,
    name: &str,
    facts: impl IntoIterator<Item = (String, String)>,
) {
    match sections.iter_mut().find(|(n, _)| n == name) {
        Some((_, all)) => all.extend(facts),
        None => sections.push((name.to_string(), facts.into_iter().collect())),
    }
}

impl Release {
    /// What players see of a record on the wiki, or in the game when `game` is set. None when no list, search or page has it.
    pub fn view(&self, record: &Record, language: &str, game: bool) -> Option<View> {
        if language == SOURCE_LANGUAGE {
            return self.view_with(self, record, language, game);
        }
        // The names of the records it links to are in that language too.
        let named = self.named(|other| in_one(self, other, language));
        self.view_with(&named, record, language, game)
    }

    /// A copy in which every record that has a name has another one.
    fn named(&self, name: impl Fn(&Record) -> String) -> Release {
        let mut out = self.clone();
        for (id, other) in &self.records {
            if let Some(field) = self.name_field(other)
                && let Some(copy) = out.records.get_mut(id)
                && copy.values.contains_key(&field.id)
            {
                copy.values.insert(
                    field.id,
                    json!({ "text": { SOURCE_LANGUAGE: name(other) } }),
                );
            }
        }
        out
    }

    /// A copy in which the name of every record is its id between two marks, so [`words`] finds the links in a text.
    pub(crate) fn linked(&self) -> Release {
        self.named(|other| format!("{EDGE}{}{EDGE}", other.id))
    }

    /// The pages the game shows, by language and then record: the texts under its name, and its facts as `[label, words]`.
    /// The words are a list of strings, and of the ids of the records it links to.
    pub(crate) fn pages(&self, languages: &[&str]) -> Value {
        let linked = self.linked();
        let words = |text: &str| words(text, &|id| json!({ "id": id }));
        let pages = languages.iter().map(|language| {
            let of_language = self.records.values().filter_map(|record| {
                self.name_field(record)?;
                let ty = self.type_by_id(record.type_id)?;
                if ty.class == Class::Page || !record.roles.is_empty() {
                    return None;
                }
                let view = self.view_with(&linked, record, language, true)?;
                let facts = view.sections.iter().flat_map(|(_, facts)| facts);
                let facts: Vec<Value> = facts
                    .map(|(label, text)| json!([label, words(text)]))
                    .collect();
                let page = json!({ "type": ty.plural, "text": view.intro, "facts": facts });
                Some((record.id.to_string(), page))
            });
            (language.to_string(), Value::Object(of_language.collect()))
        });
        Value::Object(pages.collect())
    }

    /// The view of a record. `here` is this release, with the names that links show.
    pub(crate) fn view_with(
        &self,
        here: &Release,
        record: &Record,
        language: &str,
        game: bool,
    ) -> Option<View> {
        if record.mark.is_some() {
            return None;
        }
        let ty = self.type_by_id(record.type_id)?;
        let mut out = View {
            name: in_one(self, record, language),
            kind: ty.label.clone(),
            retired: record.retired,
            ..View::default()
        };
        let name = self.name_field(record);
        for field in &ty.fields {
            let shows = !field.unshown
                && record.mark_of(field.id).is_none()
                && (!game || field.needed(Need::Client))
                && name.is_none_or(|n| n.id != field.id);
            let value = value_of(record, field).filter(|_| shows);
            let Some(value) = value.and_then(|v| seen(here, game, language, field, v)) else {
                continue;
            };
            match field.kind {
                FieldKind::Image if out.image.is_none() && field.repeat.is_none() => {
                    out.image = value.as_str().map(str::to_string);
                    continue;
                }
                // They are pictures, and there is nothing to read in their hashes.
                FieldKind::Image => continue,
                FieldKind::Blocks => {
                    out.text.extend(here.block_texts(&value));
                    continue;
                }
                _ => {}
            }
            // A record that has no name of its own is only a part of this one, so its facts are too.
            if field.kind == FieldKind::Ref
                && field.repeat.is_none()
                && let Some(part) = uuid_of(&value).and_then(|id| self.records.get(&id))
                && self.name_field(part).is_none()
                && self
                    .type_by_id(part.type_id)
                    .is_some_and(|t| t.class == Class::Entity)
                && let Some(part) = self.view_with(here, part, language, game)
            {
                let facts = part.sections.into_iter().flat_map(|(_, facts)| facts);
                add(&mut out.sections, &field.group, facts);
                continue;
            }
            let text = here.shown(field, &value);
            if text.trim().is_empty() {
                continue;
            }
            if field.translated
                && field.repeat.is_none()
                && name.is_some_and(|n| n.group == field.group)
            {
                out.intro.push(text);
                continue;
            }
            add(
                &mut out.sections,
                &field.group,
                [(field.label.clone(), text)],
            );
        }
        if !game {
            for page in self.records.values().filter(|r| r.mark.is_none()) {
                let ty = self.type_by_id(page.type_id);
                let Some(ty) = ty.filter(|t| t.class == Class::Page) else {
                    continue;
                };
                let about = ty.field("entity").and_then(|f| page.values.get(&f.id));
                if about.and_then(uuid_of) != Some(record.id) {
                    continue;
                }
                if let Some(view) = self.view_with(here, page, language, game) {
                    out.intro.extend(view.intro);
                }
                if let Some(field) = ty.blocks()
                    && page.mark_of(field.id).is_none()
                    && let Some(blocks) = page.values.get(&field.id)
                    && let Some(blocks) = seen(here, game, language, field, blocks)
                {
                    out.text.extend(here.block_texts(&blocks));
                }
            }
        }
        Some(out)
    }

    fn block_texts(&self, blocks: &Value) -> Vec<String> {
        let mut out = Vec::new();
        each_block(blocks, &[], &mut |block, _| {
            out.push(self.shown_block(block))
        });
        out
    }

    /// The field with a record's name: a page has a title.
    pub(crate) fn name_field(&self, record: &Record) -> Option<&FieldDef> {
        let ty = self.type_by_id(record.type_id)?;
        ty.field("display_name").or_else(|| ty.field("title"))
    }

    /// A record's English name, or its key when it has none.
    pub fn name_of(&self, record: &Record) -> String {
        self.name_field(record)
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
            out = format!("{out} ({})", shown_to(Some(hidden), &item_roles(item)));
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
            FieldKind::Blocks => {
                let mut lines = Vec::new();
                each_block(value, &[], &mut |block, _| {
                    lines.push(self.shown_block(block))
                });
                Some(lines.join("\n"))
            }
            FieldKind::Struct | FieldKind::Variant => {
                let case = case_of(&self.types, field, value);
                let reads = match (field.kind, case) {
                    (FieldKind::Variant, Some(case)) => case.reads.as_str(),
                    _ => field.shape_in(&self.types).map_or("", |s| &s.reads),
                };
                let holds = members(&self.types, field, value);
                let mut text = reads.to_string();
                for (member, value) in &holds {
                    let place = format!("{{{}}}", member.name);
                    if text.contains(&place) {
                        let shown = self.shown(member, value).replace('\n', ", ");
                        text = text.replace(&place, &shown);
                    }
                }
                let parts: Vec<String> = holds
                    .into_iter()
                    .filter(|(member, _)| !reads.contains(&format!("{{{}}}", member.name)))
                    .map(|(member, value)| {
                        let shown = self.shown(member, value).replace('\n', ", ");
                        (&member.label, shown)
                    })
                    .filter(|(_, shown)| reads.is_empty() || !shown.is_empty())
                    .map(|(label, shown)| format!("{label} {shown}"))
                    .collect();
                let parts = parts.join("; ");
                if !reads.is_empty() {
                    if !parts.is_empty() {
                        text = format!("{text}; {parts}");
                    }
                    return text;
                }
                Some(match case.map(|c| &c.label) {
                    Some(case) if parts.is_empty() => case.clone(),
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

    /// The words of one block, without the blocks in it, and who sees it when not everyone does.
    fn shown_block(&self, block: &Value) -> String {
        let mut words = String::new();
        self.words(&block["props"], &mut words);
        let mut out = words.trim().to_string();
        if out.is_empty() {
            let kind = block["type"].as_str().unwrap_or_default();
            out = format!("({})", kind.trim_end_matches("Block"));
        }
        if let Some(roles) = block_limit(block) {
            out = format!("{out} ({})", shown_to(Some(Mark::Internal), &roles));
        }
        out
    }

    /// Adds the words in the English text of a block, or in one that has no languages.
    fn words(&self, value: &Value, out: &mut String) {
        if let Some(link) = crate::link_of(value) {
            out.push_str(&self.value_text(&link).unwrap_or_else(|| "?".into()));
            return;
        }
        match value {
            Value::Array(items) => {
                for item in items {
                    // A text is a run of nodes. Other lists are separate things.
                    if item.get("type").is_none() {
                        out.push(' ');
                    }
                    self.words(item, out);
                }
            }
            Value::Object(parts) => {
                if let Some(texts) = crate::check::by_language(value) {
                    if let Some(english) = texts.get(SOURCE_LANGUAGE) {
                        self.words(english, out);
                    }
                    return;
                }
                let node = parts.contains_key("type");
                for (key, part) in parts {
                    match part {
                        Value::String(text) if key == "text" || key == "title" => {
                            out.push_str(text)
                        }
                        Value::String(text) if key == "emoji" => out.push_str(text),
                        Value::Array(_) | Value::Object(_) if !node || key == "children" => {
                            out.push(' ');
                            self.words(part, out);
                        }
                        _ => {}
                    }
                }
            }
            Value::String(text) => out.push_str(text),
            _ => {}
        }
    }

    /// The values behind the facts of a record's page, by the label of the fact.
    fn shown_values<'a>(&'a self, record: &'a Record, out: &mut Vec<(&'a str, Values)>) {
        fn add(types: &[TypeDef], field: &FieldDef, value: &Value, at: String, out: &mut Values) {
            let mut one = |value: &Value, at: String| {
                if !field.is_shape() {
                    out.insert(at, (value.clone(), field.better));
                    return;
                }
                if let Some(case) = case_of(types, field, value) {
                    out.insert(format!("{at}/case"), (json!(case.id), None));
                }
                for (member, value) in members(types, field, value) {
                    add(types, member, value, format!("{at}/{}", member.id), out);
                }
            };
            match field.repeat {
                None => one(value, at),
                Some(Repeat::Table) => {
                    let rows = elements(value).iter().enumerate();
                    rows.for_each(|(n, row)| one(row, format!("{at}/{n}")));
                }
                Some(_) => {
                    let items = elements(value).iter().filter(|i| item_mark(i).is_none());
                    items.for_each(|item| one(&item["value"], format!("{at}/{}", item["id"])));
                }
            }
        }
        let fields = self.type_by_id(record.type_id).into_iter();
        for field in fields.flat_map(|t| &t.fields) {
            let Some(value) =
                value_of(record, field).filter(|_| record.mark_of(field.id).is_none())
            else {
                continue;
            };
            // As in a view, a record without a name is a part of this one.
            if field.kind == FieldKind::Ref
                && field.repeat.is_none()
                && let Some(part) = uuid_of(value).and_then(|id| self.records.get(&id))
                && part.mark.is_none()
                && self.name_field(part).is_none()
            {
                self.shown_values(part, out);
                continue;
            }
            let mut values = Values::new();
            add(&self.types, field, value, String::new(), &mut values);
            out.push((&field.label, values));
        }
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
        self.each(record, &mut |field, inner, value| match inner.kind {
            FieldKind::Ref => out.extend(uuid_of(value).map(|id| (field, id))),
            FieldKind::Item => out.extend(uuid_of(&value["record"]).map(|id| (field, id))),
            FieldKind::Blocks => each_block(value, &[], &mut |block, _| {
                each_link(&block["props"], &mut |link| {
                    out.extend(link.record.map(|id| (field, id)));
                });
            }),
            _ => {}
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
            if inner.kind == FieldKind::Blocks && record.mark_of(field.id).is_none() {
                each_block(value, &[], &mut |block, limits| {
                    let state = translated(&block["props"], None, language);
                    if limits.is_empty() && matches!(state, Translated::Missing) {
                        missing += 1;
                    }
                });
            }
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
    let whole = |r: Option<&Record>| match r {
        Some(r) => shown_to(r.mark, &r.roles),
        None => shown_to(None, &Roles::new()),
    };
    row("Shown to", whole(old), whole(Some(next)));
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
        if field.kind == FieldKind::Blocks {
            let empty = Value::Null;
            let old = old_value.map_or(&empty, |(_, v)| v);
            let new = next.values.get(&field.id).unwrap_or(&empty);
            if compare_blocks((before, old), (after, new), &field.label, &mut row) {
                out.now_public.push(format!("{}, some blocks", field.label));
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
        let hidden = |r: Option<&Record>| {
            let roles = r.and_then(|r| r.limits.get(&field.id)).cloned();
            let mark = r.and_then(|r| r.marks.get(&field.id)).copied();
            shown_to(mark, &roles.unwrap_or_default())
        };
        let listed = field.kind == FieldKind::Blocks
            || field.is_list() && old_value.is_some_and(|(f, _)| f.is_list());
        if !listed || is.is_empty() {
            row(&field.label, was, is.clone());
        }
        row(
            &format!("{}, shown to", field.label),
            hidden(old),
            hidden(Some(next)),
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

/// A row for each block that is new, changed, moved or gone. Whether an internal one becomes public.
fn compare_blocks(
    (before, old): (&Release, &Value),
    (after, new): (&Release, &Value),
    label: &str,
    row: &mut dyn FnMut(&str, String, String),
) -> bool {
    fn all(blocks: &Value) -> Vec<(&Value, bool)> {
        let mut out = Vec::new();
        each_block(blocks, &[], &mut |block, limits| {
            out.push((block, !limits.is_empty()))
        });
        out
    }
    let (old, new) = (all(old), all(new));
    let same = |a: &Value, b: &Value| a["id"] == b["id"];
    let mut now_public = false;
    for (n, (block, hidden)) in new.iter().enumerate() {
        let was = old.iter().find(|(o, _)| same(o, block));
        let label = format!("{label}, block {}", n + 1);
        let shown = after.shown_block(block);
        match was {
            None => row(&label, String::new(), shown),
            Some((o, was_hidden)) => {
                now_public |= *was_hidden && !hidden;
                let before = before.shown_block(o);
                let quiet =
                    before == shown && (o["props"] != block["props"] || o["type"] != block["type"]);
                row(&label, before, shown);
                if quiet {
                    row(
                        &label,
                        String::new(),
                        "Its translations or settings changed".into(),
                    );
                }
            }
        }
    }
    for (gone, _) in old
        .iter()
        .filter(|(o, _)| !new.iter().any(|(b, _)| same(o, b)))
    {
        row(
            &format!("{label}, removed"),
            before.shown_block(gone),
            String::new(),
        );
    }
    let order = |blocks: &[(&Value, bool)], others: &[(&Value, bool)]| -> Vec<Value> {
        let kept = blocks
            .iter()
            .filter(|(b, _)| others.iter().any(|(o, _)| same(o, b)));
        kept.map(|(b, _)| b["id"].clone()).collect()
    };
    if order(&old, &new) != order(&new, &old) {
        row(label, String::new(), "In another order".into());
    }
    now_public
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

/// Who sees something, in words.
fn shown_to(mark: Option<Mark>, roles: &Roles) -> String {
    let names: Vec<&str> = roles.iter().map(String::as_str).collect();
    match mark {
        Some(Mark::Internal) if !names.is_empty() => {
            return format!("Staff only: {}", names.join(", "));
        }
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

/// The single values of a fact by where they are in it, with the way that is better for players.
type Values = BTreeMap<String, (Value, Option<Better>)>;

/// Whether the fact `label` is only better or only worse than it was. None when it also changed in another way.
fn verdict(was: &[(&str, Values)], now: &[(&str, Values)], label: &str) -> Option<&'static str> {
    let one = |all: &[(&str, Values)]| {
        let mut found = all.iter().filter(|(l, _)| *l == label);
        let first = found.next().map(|(_, values)| values.clone());
        first.filter(|_| found.next().is_none())
    };
    let (was, now) = (one(was)?, one(now)?);
    if !was.keys().eq(now.keys()) {
        return None;
    }
    let mut out = None;
    for ((old, _), (new, better)) in was.values().zip(now.values()) {
        if old == new {
            continue;
        }
        let more = new.as_i64()? > old.as_i64()?;
        let verdict = if more == ((*better)? == Better::More) {
            "better"
        } else {
            "worse"
        };
        if out.is_some_and(|o| o != verdict) {
            return None;
        }
        out = Some(verdict);
    }
    out
}

/// What readers of the website notice of one record in a release, for the patch notes and the history of its page:
/// `{ type, address, en: { name, kind, text, facts: [[label, before, after]] } }`. A fact that is only better or worse for
/// players ends with `better` or `worse`. It compares only what is public on both
/// sides, so something that was hidden before is new, and nothing tells that it was there. None when they notice nothing.
fn public_change(
    (before, before_linked): (&Release, &Release),
    (after, after_linked): (&Release, &Release),
    id: Uuid,
) -> Option<Value> {
    let next = after.records.get(&id).filter(|r| after.has_page(r))?;
    let old = before.records.get(&id).filter(|r| before.has_page(r));
    let ty = after.type_by_id(next.type_id)?;
    let (mut was_values, mut now_values) = (Vec::new(), Vec::new());
    if let Some(old) = old {
        before.shown_values(old, &mut was_values);
        after.shown_values(next, &mut now_values);
    }
    let mut out = json!({ "type": ty.label, "address": after.address(next) });
    let mut noticed = false;
    for language in languages(after) {
        let now = after.view_with(after_linked, next, language, false)?;
        let was = old.and_then(|r| before.view_with(before_linked, r, language, false));
        let kind = match &was {
            None => "new",
            Some(was) if now.retired && !was.retired => "retired",
            Some(was) if !now.retired && was.retired => "returned",
            Some(_) => "changed",
        };
        let plain = |release: &Release, text: &str| -> String {
            let name = |id: &str| {
                let found = Uuid::parse_str(id).ok();
                let found = found.and_then(|id| release.records.get(&id));
                json!(found.map(|r| in_one(release, r, language)))
            };
            let parts = words(text, &name);
            let parts = elements(&parts).iter().filter_map(Value::as_str);
            parts.collect()
        };
        let facts = |view: &View| -> Vec<(String, String)> {
            let facts = view.sections.iter().flat_map(|(_, facts)| facts);
            facts.cloned().collect()
        };
        let (new_facts, mut old_facts) = (facts(&now), was.as_ref().map_or(vec![], facts));
        let mut rows = Vec::new();
        for (label, text) in &new_facts {
            // A name can come twice, so each one is used up.
            let at = old_facts.iter().position(|(l, _)| l == label);
            let old = at.map(|at| old_facts.remove(at).1);
            // They are compared with ids for names, so another name of a record changes only that record.
            if was.is_some() && old.as_ref() != Some(text) {
                let old = old.map(|old| plain(before, &old));
                let mut row = vec![json!(old), json!(plain(after, text))];
                row.insert(0, json!(label));
                row.extend(verdict(&was_values, &now_values, label).map(|v| json!(v)));
                rows.push(json!(row));
            }
        }
        for (label, text) in old_facts {
            rows.push(json!([label, plain(before, &text), null]));
        }
        if let Some(was) = was.as_ref().filter(|was| was.name != now.name) {
            rows.insert(0, json!(["Name", was.name, now.name]));
        }
        let texts = |release: &Release, view: &View| -> Vec<String> {
            let texts = view.intro.iter().chain(&view.text);
            texts.map(|text| plain(release, text)).collect()
        };
        let text = was
            .as_ref()
            .is_some_and(|was| texts(before, was) != texts(after, &now) || was.image != now.image);
        noticed |= kind != "changed" || text || !rows.is_empty();
        out[language] = json!({ "name": now.name, "kind": kind, "text": text, "facts": rows });
    }
    noticed.then_some(out)
}

/// What readers of the website notice of a release, by record. `before` is the release that is live.
pub fn public_changes(before: &Release, after: &Release) -> Vec<(Uuid, Value)> {
    let (old, new) = (before.linked(), after.linked());
    let ids = after.records.keys();
    ids.filter_map(|id| Some((*id, public_change((before, &old), (after, &new), *id)?)))
        .collect()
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
