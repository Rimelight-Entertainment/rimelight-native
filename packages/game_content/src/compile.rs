//! The compiler: turns a checked release into packs, and compares two releases.

use crate::canonical::{self, sha256};
use crate::check::{case_of, elements, item_mark, members, uuid_of, value_of};
use crate::record::{Mark, Record, Text};
use crate::types::{FieldDef, FieldKind, Need, Repeat, TypeDef, shapes_within};
use crate::{Release, SOURCE_LANGUAGE};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// The version of the pack layout. The game refuses any other, so changing it needs a new build.
pub const PACK_FORMAT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackKind {
    /// Everything the game server needs.
    Server,
    /// Everything the game client needs. Every player can read it, so it holds nothing internal.
    Client,
    /// Ids, limits and costs for the game API.
    Rules,
    /// Everything anyone may know: nothing internal, and nothing that isn't listed.
    Public,
    /// Everything there is, with its marks.
    Staff,
}

impl PackKind {
    /// What a build of the game needs.
    pub const GAME: [PackKind; 3] = [PackKind::Server, PackKind::Client, PackKind::Rules];
    /// What a release has.
    pub const ALL: [PackKind; 5] = [
        PackKind::Server,
        PackKind::Client,
        PackKind::Rules,
        PackKind::Public,
        PackKind::Staff,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PackKind::Server => "server",
            PackKind::Client => "client",
            PackKind::Rules => "rules",
            PackKind::Public => "public",
            PackKind::Staff => "staff",
        }
    }

    fn takes(self, field: &FieldDef) -> bool {
        match self {
            // The server also needs what clients see, because it writes logs and sends the same records on.
            PackKind::Server => field.needed(Need::Server) || field.needed(Need::Client),
            PackKind::Client => field.needed(Need::Client),
            PackKind::Rules => field.needed(Need::Api),
            PackKind::Public | PackKind::Staff => true,
        }
    }

    /// Whether it leaves out what has this mark.
    fn hides(self, mark: Option<Mark>) -> bool {
        match self {
            PackKind::Client => mark == Some(Mark::Internal),
            PackKind::Public => mark.is_some(),
            _ => false,
        }
    }

    /// Whether it takes a field inside a part it takes. One that names nobody goes wherever the part goes.
    fn takes_inside(self, field: &FieldDef) -> bool {
        field.needed_by.is_empty() || self.takes(field)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Compiled {
    pub content_hash: String,
    /// Changes when a server build made for one release can't read the other.
    pub server_fingerprint: String,
    pub client_fingerprint: String,
    /// In the order they were asked for.
    pub packs: Vec<(PackKind, Value)>,
}

impl Compiled {
    /// One of the packs. Null when it wasn't asked for.
    pub fn pack(&self, kind: PackKind) -> &Value {
        let found = self.packs.iter().find(|(k, _)| *k == kind);
        found.map_or(&Value::Null, |(_, pack)| pack)
    }
}

/// Compiles the packs `kinds` of a release. Run [`crate::check()`] first: values that don't fit are left out here without a word.
pub fn compile(release: &Release, kinds: &[PackKind]) -> Result<Compiled, canonical::Error> {
    let server_fingerprint = fingerprint(release, PackKind::Server)?;
    let client_fingerprint = fingerprint(release, PackKind::Client)?;
    let packs = kinds.iter().map(|kind| {
        let fingerprint = match kind {
            PackKind::Server => Some(server_fingerprint.as_str()),
            PackKind::Client => Some(client_fingerprint.as_str()),
            _ => None,
        };
        (*kind, pack(release, *kind, fingerprint))
    });
    Ok(Compiled {
        content_hash: release.content_hash()?,
        packs: packs.collect(),
        server_fingerprint,
        client_fingerprint,
    })
}

fn languages(release: &Release) -> Vec<&str> {
    let mut all = vec![SOURCE_LANGUAGE];
    all.extend(
        release
            .languages
            .iter()
            .map(String::as_str)
            .filter(|l| *l != SOURCE_LANGUAGE),
    );
    all
}

fn pack(release: &Release, kind: PackKind, fingerprint: Option<&str>) -> Value {
    let mut types = Map::new();
    for ty in release.types.iter().filter(|t| !t.is_shape()) {
        let mut records = Map::new();
        for (id, record) in &release.records {
            if record.type_id == ty.id && !kind.hides(record.mark) {
                records.insert(id.to_string(), pack_record(release, kind, ty, record));
            }
        }
        types.insert(ty.name.clone(), Value::Object(records));
    }
    let mut out = Map::new();
    out.insert("format".into(), json!(PACK_FORMAT));
    out.insert("pack".into(), json!(kind.name()));
    out.insert("types".into(), Value::Object(types));
    if let Some(fingerprint) = fingerprint {
        out.insert("fingerprint".into(), json!(fingerprint));
    }
    if kind != PackKind::Rules {
        out.insert("languages".into(), json!(languages(release)));
    }
    Value::Object(out)
}

fn pack_record(release: &Release, kind: PackKind, ty: &TypeDef, record: &Record) -> Value {
    let mut out = Map::new();
    out.insert("key".into(), json!(record.key));
    if let Some(code) = record.code {
        out.insert("code".into(), json!(code));
    }
    if record.retired {
        out.insert("retired".into(), json!(true));
    }
    let mut hidden = Vec::new();
    for field in ty.fields.iter().filter(|f| kind.takes(f)) {
        let mark = record.mark_of(field.id);
        if kind.hides(mark) {
            continue;
        }
        if let Some(value) =
            value_of(record, field).and_then(|v| pack_value(release, kind, field, v))
        {
            out.insert(field.name.clone(), value);
            if let Some(mark) = mark {
                hidden.push((field.name.clone(), mark));
            }
        }
    }
    match kind {
        // The whole record, or the names of the values in it, that no public place may list.
        PackKind::Client if record.mark == Some(Mark::NotListed) => {
            out.insert("not_listed".into(), json!(true));
        }
        PackKind::Client if !hidden.is_empty() => {
            let names: Vec<String> = hidden.into_iter().map(|(name, _)| name).collect();
            out.insert("not_listed".into(), json!(names));
        }
        PackKind::Staff => {
            if let Some(mark) = record.mark {
                out.insert("mark".into(), json!(mark));
            } else if !hidden.is_empty() {
                let marks: Map<String, Value> =
                    hidden.into_iter().map(|(n, m)| (n, json!(m))).collect();
                out.insert("marks".into(), Value::Object(marks));
            }
        }
        _ => {}
    }
    Value::Object(out)
}

/// Everything a field holds. A list of parts keeps each item's id, and any other list is its plain values.
fn pack_value(release: &Release, kind: PackKind, field: &FieldDef, value: &Value) -> Option<Value> {
    let one = |value| pack_one(release, kind, field, value);
    match field.repeat {
        None => one(value),
        Some(Repeat::Table) => Some(elements(value).iter().filter_map(one).collect()),
        Some(_) => {
            let (mut rows, mut other) = (Vec::new(), 0);
            for item in elements(value) {
                let mark = item_mark(item);
                let packed = one(&item["value"])
                    .filter(|_| !kind.hides(mark) && !lost_a_link(release, kind, field, item));
                let Some(mut out) = packed else {
                    other += share_of(release, field, item);
                    continue;
                };
                if let Value::Object(out) = &mut out
                    && field.is_shape()
                {
                    out.insert("id".into(), item["id"].clone());
                    if item.get("retired").is_some() {
                        out.insert("retired".into(), json!(true));
                    }
                    match (kind, mark) {
                        (PackKind::Client, Some(Mark::NotListed)) => {
                            out.insert("not_listed".into(), json!(true));
                        }
                        (PackKind::Staff, Some(mark)) => {
                            out.insert("mark".into(), json!(mark));
                        }
                        _ => {}
                    }
                }
                rows.push(out);
            }
            if kind == PackKind::Public && other > 0 {
                rows.push(json!({ "other": other }));
            }
            Some(Value::Array(rows))
        }
    }
}

/// Whether an item makes no sense in a pack, because a link it needs leads to something the pack leaves out.
fn lost_a_link(release: &Release, kind: PackKind, field: &FieldDef, item: &Value) -> bool {
    field.is_shape()
        && members(&release.types, field, &item["value"])
            .into_iter()
            .filter(|(member, _)| member.required && member.repeat.is_none())
            .any(|(member, value)| hidden_link(release, kind, member, value))
}

/// Whether a value links to a record, or an item of one, that a pack leaves out.
fn hidden_link(release: &Release, kind: PackKind, field: &FieldDef, value: &Value) -> bool {
    let (id, item) = match field.kind {
        FieldKind::Ref => (uuid_of(value), None),
        FieldKind::Item => (uuid_of(&value["record"]), uuid_of(&value["item"])),
        _ => return false,
    };
    let Some(target) = id.and_then(|id| release.records.get(&id)) else {
        return false;
    };
    let list = release
        .type_by_id(target.type_id)
        .zip(field.items_of.as_ref())
        .and_then(|(ty, name)| ty.field(name));
    let hidden_item = list.is_some_and(|list| {
        let items = target.values.get(&list.id).map_or(&[][..], elements);
        let found = items.iter().find(|i| i.get("id").and_then(uuid_of) == item);
        kind.hides(target.mark_of(list.id)) || kind.hides(found.and_then(item_mark))
    });
    kind.hides(target.mark) || hidden_item
}

/// How often an item is picked, for a list whose items say so.
fn share_of(release: &Release, field: &FieldDef, item: &Value) -> i64 {
    members(&release.types, field, &item["value"])
        .into_iter()
        .filter(|(member, _)| member.share)
        .filter_map(|(_, value)| value.as_i64())
        .sum()
}

/// Whether anything hidden shows in the public pack. The release is compiled again with every hidden value changed, and the
/// result must be the same. The sums of hidden shares may differ.
pub(crate) fn leaks(release: &Release) -> bool {
    let mut other = release.clone();
    for record in other.records.values_mut() {
        if record.mark.is_some() {
            record.key.push_str(".changed");
            record.code = record.code.map(|c| c + 1);
        }
        let (whole, marks) = (record.mark, &record.marks);
        for (field, value) in &mut record.values {
            scramble(value, whole.is_some() || marks.contains_key(field));
        }
    }
    let public = |release: &Release| {
        let mut pack = pack(release, PackKind::Public, None);
        forget_others(&mut pack);
        pack
    };
    public(release) != public(&other)
}

/// Changes a value, or only the hidden items in it. Ids stay: they are what links and names go by.
fn scramble(value: &mut Value, hidden: bool) {
    match value {
        Value::Array(rows) => {
            for row in rows {
                let hidden = hidden || item_mark(row).is_some();
                match row.get_mut("value") {
                    Some(value) => scramble(value, hidden),
                    None => scramble(row, hidden),
                }
            }
        }
        Value::Object(values) => values.values_mut().for_each(|v| scramble(v, hidden)),
        Value::Number(n) if hidden => *value = json!(n.as_i64().unwrap_or_default() + 1),
        Value::Bool(yes) if hidden => *yes = !*yes,
        Value::String(text) if hidden && uuid::Uuid::parse_str(text).is_err() => {
            text.push_str(" changed");
        }
        _ => {}
    }
}

fn forget_others(value: &mut Value) {
    match value {
        Value::Array(rows) => {
            rows.retain(|r| r.get("other").is_none());
            rows.iter_mut().for_each(forget_others);
        }
        Value::Object(values) => values.values_mut().for_each(forget_others),
        _ => {}
    }
}

fn pack_one(release: &Release, kind: PackKind, field: &FieldDef, value: &Value) -> Option<Value> {
    if hidden_link(release, kind, field, value) {
        return None;
    }
    Some(match field.kind {
        FieldKind::Struct | FieldKind::Variant => {
            let mut out = Map::new();
            if field.kind == FieldKind::Variant {
                let case = case_of(&release.types, field, value)?;
                out.insert("case".into(), json!(case.name));
            }
            for (member, value) in members(&release.types, field, value) {
                if kind.takes_inside(member)
                    && let Some(value) = pack_value(release, kind, member, value)
                {
                    out.insert(member.name.clone(), value);
                }
            }
            Value::Object(out)
        }
        FieldKind::Text | FieldKind::RichText if field.translated => {
            let text = Text::from_value(value)?;
            let mut out = Map::new();
            for language in languages(release) {
                if let Some(text) = text.get(language) {
                    out.insert(language.to_string(), json!(text));
                }
            }
            if out.is_empty() {
                return None;
            }
            Value::Object(out)
        }
        FieldKind::Enum => {
            let id = uuid_of(value)?;
            json!(field.options.iter().find(|o| o.id == id)?.name)
        }
        FieldKind::Ref => json!(uuid_of(value)?.to_string()),
        _ => value.clone(),
    })
}

/// The hash of everything a build's generated code depends on. Labels, help and limits don't count.
pub(crate) fn fingerprint(release: &Release, kind: PackKind) -> Result<String, canonical::Error> {
    let mut types = Map::new();
    let mut used = BTreeSet::new();
    for ty in release.types.iter().filter(|t| !t.is_shape()) {
        let taken: Vec<&FieldDef> = ty.fields.iter().filter(|f| kind.takes(f)).collect();
        for shape in taken.iter().filter_map(|f| f.shape_in(&release.types)) {
            used.insert(shape.name.as_str());
            used.extend(shapes_within(&release.types, shape));
        }
        let fields: Vec<Value> = taken.into_iter().map(structure).collect();
        types.insert(
            ty.id.to_string(),
            json!({ "name": ty.name, "fields": fields }),
        );
    }
    let constants: Vec<Value> = release
        .records
        .values()
        .filter(|r| r.used_by_code)
        .map(|r| json!([r.id, r.key]))
        .collect();
    let mut all = json!({
        "format": PACK_FORMAT, "pack": kind.name(), "types": types, "constants": constants,
    });
    let inside = |fields: &[FieldDef]| -> Vec<Value> {
        let taken = fields.iter().filter(|f| kind.takes_inside(f));
        taken.map(structure).collect()
    };
    let shapes: Map<String, Value> = used
        .into_iter()
        .filter_map(|name| release.type_by_name(name))
        .map(|shape| {
            let cases: Vec<Value> = shape
                .cases
                .iter()
                .map(|c| json!({ "name": c.name, "fields": inside(&c.fields) }))
                .collect();
            let about = json!({ "fields": inside(&shape.fields), "cases": cases });
            (shape.name.clone(), about)
        })
        .collect();
    if !shapes.is_empty() {
        all["shapes"] = Value::Object(shapes);
    }
    Ok(sha256(canonical::to_string(&all)?.as_bytes()))
}

/// What the generated code for a field depends on.
fn structure(field: &FieldDef) -> Value {
    let options: Vec<&str> = field.options.iter().map(|o| o.name.as_str()).collect();
    let mut out = json!({
        "id": field.id, "name": field.name, "kind": field.kind, "translated": field.translated,
        "to": field.to, "options": options,
    });
    if let Some(repeat) = field.repeat {
        // Both kinds of list are read the same way.
        out["repeat"] = json!(if repeat == Repeat::Table {
            "table"
        } else {
            "list"
        });
    }
    if let Some(places) = field.places {
        out["places"] = json!(places);
    }
    if let Some(shape) = &field.shape {
        out["shape"] = json!(shape);
    }
    if !field.tokens.is_empty() {
        let names: Vec<&str> = field.tokens.iter().map(|t| t.name.as_str()).collect();
        out["tokens"] = json!(names);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReleaseClass {
    /// Only what people read. It can go live without a test.
    Text,
    /// Game data that existing builds can load. Tested first.
    Data,
    /// Needs a new build, which everyone must have.
    Game,
}

impl ReleaseClass {
    /// The name the server uses.
    pub fn name(self) -> &'static str {
        match self {
            ReleaseClass::Text => "text",
            ReleaseClass::Data => "data",
            ReleaseClass::Game => "game",
        }
    }

    /// What people call it.
    pub fn label(self) -> &'static str {
        match self {
            ReleaseClass::Text => "Text fix",
            ReleaseClass::Data => "Data update",
            ReleaseClass::Game => "Game update",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Text, Self::Data, Self::Game]
            .into_iter()
            .find(|c| c.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Classified {
    pub class: ReleaseClass,
    pub reasons: Vec<String>,
}

/// The class of `next` compared with `live`, and why. `None` when nothing changed. `needs_build` is what an editor sets
/// when the change needs art or behaviour the compiler can't see; it can only raise the class.
pub fn classify(
    live: &Release,
    next: &Release,
    needs_build: bool,
) -> Result<Option<Classified>, canonical::Error> {
    let mut reasons = Vec::new();
    for (kind, name) in [(PackKind::Server, "server"), (PackKind::Client, "client")] {
        if fingerprint(live, kind)? != fingerprint(next, kind)? {
            reasons.push(format!("the game {name} needs new code to read it"));
        }
    }
    if needs_build {
        reasons.push("a change is marked as needing a new build".into());
    }
    if !reasons.is_empty() {
        return Ok(Some(Classified {
            class: ReleaseClass::Game,
            reasons,
        }));
    }
    let (before, after) = (without_text(live), without_text(next));
    for kind in PackKind::GAME {
        if canonical::to_string(&pack(&before, kind, None))?
            != canonical::to_string(&pack(&after, kind, None))?
        {
            reasons.push(format!("the {} pack has different game data", kind.name()));
        }
    }
    let changed = live != next;
    let class = if reasons.is_empty() {
        ReleaseClass::Text
    } else {
        ReleaseClass::Data
    };
    if class == ReleaseClass::Text {
        reasons.push("only text, labels or marks changed".into());
    }
    Ok(changed.then_some(Classified { class, reasons }))
}

/// The release with no display text and no not-listed marks, so only game data is left to compare. Internal marks stay:
/// they decide which pack a value is in.
fn without_text(release: &Release) -> Release {
    let mut out = release.clone();
    out.languages.clear();
    for ty in &mut out.types {
        ty.fields.retain(|f| !f.is_text());
        for case in &mut ty.cases {
            case.fields.retain(|f| !f.is_text());
        }
    }
    for record in out.records.values_mut() {
        record.mark = record.mark.filter(|m| *m == Mark::Internal);
        record.marks.retain(|_, m| *m == Mark::Internal);
        record.values.values_mut().for_each(list_every_item);
    }
    out
}

/// Takes the not-listed marks off list items.
fn list_every_item(value: &mut Value) {
    match value {
        Value::Array(rows) => {
            for row in rows {
                if item_mark(row) == Some(Mark::NotListed)
                    && let Some(row) = row.as_object_mut()
                {
                    row.remove("mark");
                }
                list_every_item(row);
            }
        }
        Value::Object(values) => values.values_mut().for_each(list_every_item),
        _ => {}
    }
}
