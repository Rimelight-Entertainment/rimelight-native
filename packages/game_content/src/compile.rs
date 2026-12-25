//! The compiler: turns a checked release into packs, and compares two releases.

use crate::canonical::{self, sha256};
use crate::check::{
    block_limit, by_language, case_of, elements, item_mark, link_of, members, uuid_of, value_of,
};
use crate::record::{Mark, Record, Text};
use crate::review::words;
use crate::types::{Class, FieldDef, FieldKind, Need, Repeat, TypeDef, shapes_within};
use crate::{Release, SOURCE_LANGUAGE};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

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
    /// Everything anyone may know: nothing internal, and nothing that isn't listed. It also has every page of the website,
    /// so the companion app needs nothing else.
    Public,
    /// Everything there is, with its marks.
    Staff,
    /// What the public website shows: the list of its files, by path. The files themselves are in the [`PackKind::WebPart`]s.
    Web,
    /// Some of the website's files. There are as many parts as the list needs.
    WebPart,
}

impl PackKind {
    /// What a build of the game needs.
    pub const GAME: [PackKind; 3] = [PackKind::Server, PackKind::Client, PackKind::Rules];
    /// What a release has. The list of the website's files brings its parts along.
    pub const ALL: [PackKind; 6] = [
        PackKind::Server,
        PackKind::Client,
        PackKind::Rules,
        PackKind::Public,
        PackKind::Staff,
        PackKind::Web,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PackKind::Server => "server",
            PackKind::Client => "client",
            PackKind::Rules => "rules",
            PackKind::Public => "public",
            PackKind::Staff => "staff",
            PackKind::Web => "web",
            PackKind::WebPart => "web_part",
        }
    }

    fn takes(self, field: &FieldDef) -> bool {
        match self {
            // The server also needs what clients see, because it writes logs and sends the same records on.
            PackKind::Server => field.needed(Need::Server) || field.needed(Need::Client),
            PackKind::Client => field.needed(Need::Client),
            PackKind::Rules => field.needed(Need::Api),
            PackKind::Public | PackKind::Staff | PackKind::Web | PackKind::WebPart => true,
        }
    }

    /// Whether it has the records of a type. The game doesn't read pages.
    fn takes_type(self, ty: &TypeDef) -> bool {
        !ty.is_shape() && (ty.class != Class::Page || !Self::GAME.contains(&self))
    }

    /// Whether it leaves out what has this mark.
    fn hides(self, mark: Option<Mark>) -> bool {
        match self {
            PackKind::Client => mark == Some(Mark::Internal),
            PackKind::Public | PackKind::Web => mark.is_some(),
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
    let mut packs = Vec::new();
    for kind in kinds {
        if *kind == PackKind::Web {
            let (list, parts) = web(release)?;
            packs.push((PackKind::Web, list));
            packs.extend(parts.into_iter().map(|part| (PackKind::WebPart, part)));
            continue;
        }
        let fingerprint = match kind {
            PackKind::Server => Some(server_fingerprint.as_str()),
            PackKind::Client => Some(client_fingerprint.as_str()),
            _ => None,
        };
        let mut out = pack(release, *kind, fingerprint);
        if matches!(kind, PackKind::Server | PackKind::Client) {
            out["pages"] = release.pages(&languages(release));
        }
        if *kind == PackKind::Public {
            out["wiki"] = wiki(release)?;
        }
        packs.push((*kind, out));
    }
    Ok(Compiled {
        content_hash: release.content_hash()?,
        packs,
        server_fingerprint,
        client_fingerprint,
    })
}

/// The languages that are on, English first.
pub fn languages(release: &Release) -> Vec<&str> {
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
    for ty in release.types.iter().filter(|t| kind.takes_type(t)) {
        let mut records = Map::new();
        for (id, record) in &release.records {
            // One limited to roles is for staff alone. Everyone with the repository can read the server pack.
            let limited = kind != PackKind::Staff && !record.roles.is_empty();
            if record.type_id == ty.id && !kind.hides(record.mark) && !limited {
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

/// How many of the website's files are in one part. The server reads a whole part to copy a few files of it.
const PART: usize = 200;

/// A name as it is written in an address: `resource-nodes`.
fn in_address(name: &str) -> String {
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    let words: Vec<String> = words
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    words.join("-")
}

impl Release {
    /// Whether the website has a page for a record. Without a name, a record is only a part of others.
    pub(crate) fn has_page(&self, record: &Record) -> bool {
        record.mark.is_none()
            && record.roles.is_empty()
            && self.name_field(record).is_some()
            && self.about(record).is_none()
    }

    /// Everything that anyone can read once the wiki is open, by the name of its type.
    pub fn public_names(&self) -> Vec<(&str, Vec<String>)> {
        let mut out = Vec::new();
        for ty in self.types.iter().filter(|t| !t.is_shape()) {
            let public = |r: &&Record| r.type_id == ty.id && r.mark.is_none() && r.roles.is_empty();
            let records = self.records.values().filter(public);
            let mut names: Vec<String> = records.map(|r| self.name_of(r)).collect();
            names.sort_by_key(|name| name.to_lowercase());
            if !names.is_empty() {
                out.push((ty.plural.as_str(), names));
            }
        }
        out
    }

    /// The record that a page is about.
    fn about(&self, page: &Record) -> Option<Uuid> {
        let ty = self.type_by_id(page.type_id)?;
        let field = ty.field("entity").filter(|_| ty.class == Class::Page)?;
        uuid_of(page.values.get(&field.id)?)
    }

    /// Where the website shows a record, such as `items/ore-copper`. A page of its own can have another address than its key.
    pub fn address(&self, record: &Record) -> Option<String> {
        let ty = self.type_by_id(record.type_id)?;
        let own = ty
            .field("address")
            .and_then(|f| record.values.get(&f.id)?.as_str())
            .map(in_address)
            .filter(|a| !a.is_empty());
        let key = record.key.split_once('.').map_or("", |(_, rest)| rest);
        let last = own.unwrap_or_else(|| in_address(key));
        Some(format!("{}/{last}", in_address(&ty.plural)))
    }
}

/// The website's files by path, and the texts its search finds them by.
struct WebFile {
    text: String,
    /// Of a page: the record, its name, and its words.
    search: Option<Value>,
}

/// What the website shows, in one language per file: `en/index` lists the types, `en/items` the records of one, and
/// `en/items/ore-copper` is a page, with the text of the page about the record. The first two name the files they lead to by
/// hash, so a reader who has the index of a release reads that release to the end.
fn web_files(release: &Release) -> Result<BTreeMap<String, WebFile>, canonical::Error> {
    let linked = release.linked();
    let texts: BTreeMap<Uuid, &Record> = release
        .records
        .values()
        .filter(|r| r.mark.is_none() && r.roles.is_empty())
        .filter_map(|r| Some((release.about(r)?, r)))
        .collect();
    let mut files = BTreeMap::new();
    let write = |value: &Value| -> Result<(String, String), canonical::Error> {
        let text = canonical::to_string(value)?;
        Ok((sha256(text.as_bytes()), text))
    };
    for language in languages(release) {
        let mut types = Vec::new();
        for ty in release.types.iter().filter(|t| !t.is_shape()) {
            let of_type = release
                .records
                .values()
                .filter(|r| r.type_id == ty.id && release.has_page(r));
            let mut rows = Vec::new();
            for record in of_type {
                let Some(address) = release.address(record) else {
                    continue;
                };
                let text = texts.get(&record.id).copied().unwrap_or(record);
                let Some(file) = web_page(release, &linked, record, text, language) else {
                    continue;
                };
                let (hash, text) = write(&file)?;
                let mut row = json!({ "file": hash, "intro": file["intro"][0] });
                for part in ["id", "name", "address", "code", "image", "retired"] {
                    if let Some(value) = file.get(part) {
                        row[part] = value.clone();
                    }
                }
                rows.push(row);
                let mut words = Vec::new();
                plain(&file["intro"], &mut words);
                plain(&file["sections"], &mut words);
                plain(&file["blocks"], &mut words);
                let search = json!({
                    "id": record.id, "name": file["name"], "label": ty.label,
                    "intro": file["intro"][0].as_str().unwrap_or_default(), "words": words.join(" "),
                });
                files.insert(
                    format!("{language}/{address}"),
                    WebFile {
                        text,
                        search: Some(search),
                    },
                );
            }
            if rows.is_empty() {
                continue;
            }
            let name = |row: &Value| row["name"].as_str().unwrap_or_default().to_lowercase();
            rows.sort_by_key(name);
            let address = in_address(&ty.plural);
            let mut head = json!({ "type": ty.name, "label": ty.label, "plural": ty.plural, "address": address });
            let count = rows.len();
            let mut list = head.clone();
            list["records"] = json!(rows);
            let (hash, text) = write(&list)?;
            files.insert(
                format!("{language}/{address}"),
                WebFile { text, search: None },
            );
            head["count"] = json!(count);
            head["file"] = json!(hash);
            types.push(head);
        }
        let (_, text) = write(&json!({ "language": language, "types": types }))?;
        files.insert(format!("{language}/index"), WebFile { text, search: None });
    }
    Ok(files)
}

/// One page: what the view of a record has, with links, and the blocks of the text `text`.
fn web_page(
    release: &Release,
    linked: &Release,
    record: &Record,
    text: &Record,
    language: &str,
) -> Option<Value> {
    let ty = release.type_by_id(record.type_id)?;
    let view = release.view_with(linked, record, language, false)?;
    let link = |id: &str| {
        let to = Uuid::parse_str(id)
            .ok()
            .and_then(|id| release.records.get(&id));
        let mut out = json!({ "text": to.map(|r| in_one(release, r, language)) });
        if let Some(to) = to.filter(|r| release.has_page(r)) {
            out["to"] = json!(release.address(to));
        }
        out
    };
    let mut others = Vec::new();
    hidden_shares(release, record, &mut others);
    let mut sections = Vec::new();
    for (name, facts) in &view.sections {
        let mut rows = Vec::new();
        for (label, text) in facts {
            let mut words = words(text, &link);
            for (_, share) in others.iter().filter(|(l, _)| l == label) {
                if let Some(words) = words.as_array_mut() {
                    words.push(json!({ "other": share }));
                }
            }
            rows.push(json!([label, words]));
        }
        sections.push(json!({ "name": name, "facts": rows }));
    }
    let mut out = json!({
        "id": record.id, "type": ty.name, "label": ty.label, "plural": ty.plural, "list": in_address(&ty.plural),
        "address": release.address(record), "language": language, "name": in_one(release, record, language),
        "intro": view.intro, "sections": sections,
    });
    if let Some(code) = record.code {
        out["code"] = json!(code);
    }
    if record.retired {
        out["retired"] = json!(true);
    }
    if let Some(image) = view.image {
        out["image"] = json!(image);
    }
    let blocks = release.type_by_id(text.type_id).and_then(TypeDef::blocks);
    if let Some(field) = blocks.filter(|f| text.mark_of(f.id).is_none())
        && let Some(blocks) = text.values.get(&field.id)
    {
        let mut blocks = pack_blocks(PackKind::Web, blocks, &languages(release));
        in_language(release, &mut blocks, language);
        out["blocks"] = blocks;
    }
    Some(out)
}

/// The sum of the hidden items of each list with chances, by the list's label, so those that show still add up. A record
/// without a name is a part of this one.
fn hidden_shares(release: &Release, record: &Record, out: &mut Vec<(String, String)>) {
    let fields = release.type_by_id(record.type_id).into_iter();
    for field in fields.flat_map(|t| &t.fields) {
        let Some(value) = value_of(record, field).filter(|_| record.mark_of(field.id).is_none())
        else {
            continue;
        };
        if field.is_list() {
            let hidden = elements(value).iter().filter(|item| {
                item_mark(item).is_some() || lost_a_link(release, PackKind::Web, field, item)
            });
            let (mut sum, mut share) = (0, None);
            for item in hidden {
                sum += share_of(release, field, item);
                let parts = members(&release.types, field, &item["value"]).into_iter();
                share = share.or(parts.map(|(member, _)| member).find(|m| m.share));
            }
            if let Some(share) = share.filter(|_| sum > 0) {
                out.push((field.label.clone(), release.shown(share, &json!(sum))));
            }
        } else if field.kind == FieldKind::Ref
            && let Some(part) = uuid_of(value).and_then(|id| release.records.get(&id))
            && part.mark.is_none()
            && release.name_field(part).is_none()
        {
            hidden_shares(release, part, out);
        }
    }
}

/// The words of a page, without its structure.
fn plain(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|v| plain(v, out)),
        Value::Object(parts) => {
            for (name, part) in parts {
                // The rest are ids, addresses and settings.
                let holds_words = matches!(name.as_str(), "text" | "title" | "facts" | "name")
                    || !part.is_string();
                if holds_words {
                    plain(part, out);
                }
            }
        }
        _ => {}
    }
}

/// The hashes of the parts that the website's files are in, if this pack is their list.
pub fn web_parts(pack: &str) -> serde_json::Result<Vec<String>> {
    let pack: Value = serde_json::from_str(pack)?;
    let parts = elements(&pack["parts"]).iter();
    Ok(parts
        .filter(|_| pack["pack"] == PackKind::Web.name())
        .filter_map(|part| Some(part["hash"].as_str()?.to_string()))
        .collect())
}

/// The website's pages by language, under their types. A type is as in the website's index, with its `pages` in order.
fn wiki(release: &Release) -> Result<Value, canonical::Error> {
    let files = web_files(release)?;
    let read = |path: String| -> Result<Value, canonical::Error> {
        let text = files.get(&path).map_or("null", |file| &file.text);
        Ok(serde_json::from_str(text)?)
    };
    let mut out = Map::new();
    for language in languages(release) {
        let mut types = Vec::new();
        for ty in elements(&read(format!("{language}/index"))?["types"]) {
            let address = ty["address"].as_str().unwrap_or_default();
            let list = read(format!("{language}/{address}"))?;
            let pages = elements(&list["records"]).iter().map(|row| {
                read(format!(
                    "{language}/{}",
                    row["address"].as_str().unwrap_or_default()
                ))
            });
            types.push(json!({
                "type": ty["type"], "label": ty["label"], "plural": ty["plural"], "address": address,
                "pages": pages.collect::<Result<Vec<_>, _>>()?,
            }));
        }
        out.insert(language.into(), json!(types));
    }
    Ok(Value::Object(out))
}

/// The list of the website's files by path, and the files in parts. A part has the exact text of each file by its hash.
fn web(release: &Release) -> Result<(Value, Vec<Value>), canonical::Error> {
    let files: Vec<(String, WebFile)> = web_files(release)?.into_iter().collect();
    let (mut parts, mut list, mut index) = (Vec::new(), Vec::new(), Map::new());
    for some in files.chunks(PART) {
        let (mut paths, mut texts) = (Map::new(), Map::new());
        for (path, file) in some {
            let hash = sha256(file.text.as_bytes());
            if let Some(language) = path.strip_suffix("/index") {
                index.insert(language.into(), json!(hash));
            }
            let mut entry = json!({ "path": path, "text": file.text });
            if let Some(search) = &file.search {
                entry["search"] = search.clone();
            }
            paths.insert(path.clone(), json!(hash));
            texts.insert(hash, entry);
        }
        let part =
            json!({ "format": PACK_FORMAT, "pack": PackKind::WebPart.name(), "files": texts });
        let hash = sha256(canonical::to_pretty(&part)?.as_bytes());
        list.push(json!({ "hash": hash, "files": paths }));
        parts.push(part);
    }
    let images: BTreeSet<String> = release
        .records
        .values()
        .filter(|r| release.has_page(r))
        .filter_map(|r| release.view_with(release, r, SOURCE_LANGUAGE, false)?.image)
        .collect();
    let list = json!({
        "format": PACK_FORMAT, "pack": PackKind::Web.name(), "languages": languages(release), "index": index,
        "parts": list, "images": images,
    });
    Ok((list, parts))
}

/// A record's name in a language.
pub(crate) fn in_one(release: &Release, record: &Record, language: &str) -> String {
    release
        .name_field(record)
        .and_then(|f| Text::from_value(record.values.get(&f.id)?))
        .and_then(|t| t.get(language).map(str::to_string))
        .unwrap_or_else(|| release.name_of(record))
}

/// Keeps one language of every text in a packed record, and writes out the values and names that texts show.
fn in_language(release: &Release, value: &mut Value, language: &str) {
    if let Some(texts) = by_language(value) {
        let full = |l: &str| {
            texts
                .get(l)
                .filter(|t| !matches!(t, Value::String(s) if s.trim().is_empty()))
        };
        *value = full(language)
            .or(full(SOURCE_LANGUAGE))
            .cloned()
            .unwrap_or_default();
    }
    if let Some(link) = link_of(value) {
        let text = match (
            link.field,
            link.record.and_then(|id| release.records.get(&id)),
        ) {
            (None, Some(record)) => Some(in_one(release, record, language)),
            _ => release.value_text(&link),
        };
        value["text"] = json!(text.unwrap_or_default());
        let record = link.record.and_then(|id| release.records.get(&id));
        if let Some(record) = record.filter(|r| link.field.is_none() && release.has_page(r)) {
            value["to"] = json!(release.address(record));
        }
        return;
    }
    match value {
        Value::Array(items) => items
            .iter_mut()
            .for_each(|v| in_language(release, v, language)),
        Value::Object(parts) => parts
            .values_mut()
            .for_each(|v| in_language(release, v, language)),
        _ => {}
    }
}

/// The blocks a pack shows, with their texts in the languages that are on.
fn pack_blocks(kind: PackKind, blocks: &Value, languages: &[&str]) -> Value {
    fn languages_on(value: &mut Value, languages: &[&str]) {
        let texts = by_language(value).is_some();
        match value {
            Value::Object(parts) if texts => parts.retain(|l, _| languages.contains(&l.as_str())),
            Value::Object(parts) => {
                parts.values_mut().for_each(|v| languages_on(v, languages));
            }
            Value::Array(items) => items.iter_mut().for_each(|v| languages_on(v, languages)),
            _ => {}
        }
    }
    elements(blocks)
        .iter()
        .filter(|block| kind == PackKind::Staff || block_limit(block).is_none())
        .map(|block| {
            let mut out =
                json!({ "id": block["id"], "type": block["type"], "props": block["props"] });
            languages_on(&mut out["props"], languages);
            if kind == PackKind::Staff {
                for part in ["visibility", "allowedRoles", "requiredPermission"] {
                    if let Some(value) = block.get(part) {
                        out[part] = value.clone();
                    }
                }
            }
            if let Some(children) = block.get("children") {
                out["children"] = pack_blocks(kind, children, languages);
            }
            out
        })
        .collect()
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
    // The game runs the steps, and everyone else reads the text.
    if ty.class == Class::Formula
        && matches!(kind, PackKind::Server | PackKind::Client)
        && let Some(text) = out.get_mut("expression")
    {
        let ready = release.formula(record).and_then(Result::ok);
        *text = json!(ready.map(|r| r.formula.packed()).unwrap_or_default());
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
            if !record.roles.is_empty() {
                out.insert("roles".into(), json!(record.roles));
            }
            if !record.limits.is_empty() {
                let limits: Map<String, Value> = ty
                    .fields
                    .iter()
                    .filter_map(|f| Some((f.name.clone(), json!(record.limits.get(&f.id)?))))
                    .collect();
                out.insert("limits".into(), Value::Object(limits));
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
                            if let Some(roles) = item.get("roles") {
                                out.insert("roles".into(), roles.clone());
                            }
                        }
                        _ => {}
                    }
                }
                rows.push(out);
            }
            if matches!(kind, PackKind::Public | PackKind::Web) && other > 0 {
                rows.push(json!({ "other": other }));
            }
            Some(Value::Array(rows))
        }
    }
}

/// What players see of a value, in its stored form and with every text in one language. `game` leaves out what only the web
/// shows. None when they see nothing of it.
pub(crate) fn seen(
    release: &Release,
    game: bool,
    language: &str,
    field: &FieldDef,
    value: &Value,
) -> Option<Value> {
    let one = |value| seen_one(release, game, language, field, value);
    match field.repeat {
        None => one(value),
        Some(Repeat::Table) => Some(
            elements(value)
                .iter()
                .map(|row| one(row).unwrap_or_default())
                .collect(),
        ),
        Some(_) => {
            let items: Vec<Value> = elements(value)
                .iter()
                .filter(|item| item_mark(item).is_none())
                .filter(|item| !lost_a_link(release, PackKind::Web, field, item))
                .filter_map(|item| {
                    let mut out = item.clone();
                    out["value"] = one(&item["value"])?;
                    Some(out)
                })
                .collect();
            (!items.is_empty()).then_some(Value::Array(items))
        }
    }
}

fn seen_one(
    release: &Release,
    game: bool,
    language: &str,
    field: &FieldDef,
    value: &Value,
) -> Option<Value> {
    if hidden_link(release, PackKind::Web, field, value) {
        return None;
    }
    if field.is_shape() {
        let parts: Map<String, Value> = members(&release.types, field, value)
            .into_iter()
            .filter(|(member, _)| !game || PackKind::Client.takes_inside(member))
            .filter_map(|(member, value)| {
                let value = seen(release, game, language, member, value)?;
                Some((member.id.to_string(), value))
            })
            .collect();
        return Some(match field.kind {
            FieldKind::Variant => json!({ "case": value["case"], "values": parts }),
            _ => Value::Object(parts),
        });
    }
    if field.kind == FieldKind::Blocks {
        let mut blocks = pack_blocks(PackKind::Web, value, &[language, SOURCE_LANGUAGE]);
        in_language(release, &mut blocks, language);
        return Some(blocks);
    }
    if field.translated {
        let text = Text::from_value(value)?;
        let words = text.get(language).or(text.get(SOURCE_LANGUAGE))?;
        return Some(json!({ "text": { SOURCE_LANGUAGE: words } }));
    }
    Some(value.clone())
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
        let blocks: Vec<Uuid> = release
            .types
            .iter()
            .filter_map(|t| Some(t.blocks()?.id))
            .collect();
        for (field, value) in &mut record.values {
            let hidden = whole.is_some() || marks.contains_key(field);
            match blocks.contains(field) {
                true => scramble_blocks(value, hidden),
                false => scramble(value, hidden),
            }
        }
    }
    let public = |release: &Release| {
        let mut pack = pack(release, PackKind::Public, None);
        forget_others(&mut pack);
        pack
    };
    let pages = |release: &Release| -> Vec<(String, Value)> {
        let files = web_files(release).unwrap_or_default().into_iter();
        // The lists name pages by hash, which the sums of hidden shares are in.
        let pages = files.filter(|(_, file)| file.search.is_some());
        pages
            .map(|(path, file)| {
                let mut page = serde_json::from_str(&file.text).unwrap_or_default();
                forget_others(&mut page);
                (path, page)
            })
            .collect()
    };
    public(release) != public(&other) || pages(release) != pages(&other)
}

/// Changes what the hidden blocks of a page hold.
fn scramble_blocks(blocks: &mut Value, hidden: bool) {
    for block in blocks.as_array_mut().into_iter().flatten() {
        let hidden = hidden || block_limit(block).is_some();
        scramble(&mut block["props"], hidden);
        if let Some(children) = block.get_mut("children") {
            scramble_blocks(children, hidden);
        }
    }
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
        Value::String(text) if hidden && Uuid::parse_str(text).is_err() => {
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
        FieldKind::Blocks => pack_blocks(kind, value, &languages(release)),
        _ => value.clone(),
    })
}

/// The hash of everything a build's generated code depends on. Labels, help and limits don't count.
pub(crate) fn fingerprint(release: &Release, kind: PackKind) -> Result<String, canonical::Error> {
    let mut types = Map::new();
    let mut used = BTreeSet::new();
    for ty in release.types.iter().filter(|t| kind.takes_type(t)) {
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
        .map(|r| match release.formula(r) {
            // The code that runs it names its inputs.
            Some(Ok(ready)) => json!([r.id, r.key, ready.inputs]),
            _ => json!([r.id, r.key]),
        })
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
        ty.fields.retain(|f| !f.translated);
        for case in &mut ty.cases {
            case.fields.retain(|f| !f.translated);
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
