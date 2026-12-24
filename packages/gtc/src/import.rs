//! `gtc import`: creates or changes drafts from a readable file, which names types, fields and options by code name and
//! other records by key. An image is a file, named by its path from the import file.

use crate::files::{Project, read};
use crate::server::Server;
use anyhow::{Context, Result, bail};
use game_content::{
    FieldDef, FieldKind, Mark, Record, Release, Repeat, Text, TypeDef, canonical, converted,
    type_changes,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    #[serde(rename = "type")]
    type_name: String,
    key: String,
    id: Option<Uuid>,
    code: Option<u32>,
    #[serde(default)]
    retired: bool,
    #[serde(default)]
    used_by_code: bool,
    mark: Option<Mark>,
    /// Whether it may go in a release as it is.
    #[serde(default = "yes")]
    ready: bool,
    #[serde(default)]
    values: BTreeMap<String, Value>,
}

fn yes() -> bool {
    true
}

/// Creates every record first and fills them in afterwards, so records may point to each other in any order. Values the
/// file doesn't mention stay as they are.
pub fn import(project: &Project, file: &str) -> Result<()> {
    let folder = Path::new(file).parent().unwrap_or(Path::new("."));
    let entries: Vec<Entry> =
        serde_json::from_str(&read(Path::new(file))?).context(file.to_string())?;
    let server = Server::new(project)?;
    let release = server.stage()?.everything();
    let mut drafts = Vec::new();
    let mut ids: BTreeMap<String, Uuid> = release
        .records
        .values()
        .map(|r| (r.key.clone(), r.id))
        .collect();
    for entry in &entries {
        let ty = type_of(&release, entry)?;
        let draft = match server.draft_by_key(&entry.key)? {
            Some(draft) => draft,
            None => server.create(ty.id, &entry.key, entry.id, entry.code)?,
        };
        if entry.id.is_some_and(|id| id != draft.id) {
            bail!("{} already exists with another id", entry.key);
        }
        ids.insert(draft.key.clone(), draft.id);
        drafts.push(draft);
    }
    let reader = Reader {
        types: &release.types,
        ids: &ids,
        folder,
        server: &server,
    };
    let mut saved = 0;
    for (entry, draft) in entries.iter().zip(&drafts) {
        let ty = type_of(&release, entry)?;
        let mut record = match &draft.body {
            Some(body) => serde_json::from_str(body)?,
            None => Record {
                id: draft.id,
                type_id: ty.id,
                key: draft.key.clone(),
                code: draft.code,
                retired: false,
                used_by_code: false,
                mark: None,
                values: BTreeMap::new(),
                marks: BTreeMap::new(),
                roles: Default::default(),
                limits: BTreeMap::new(),
            },
        };
        record.retired = entry.retired;
        record.used_by_code = entry.used_by_code;
        record.mark = entry.mark;
        for (name, value) in &entry.values {
            let field = ty
                .field(name)
                .with_context(|| format!("{}: {} has no field {name}", entry.key, ty.name))?;
            let mut place = vec![draft.id.to_string(), field.id.to_string()];
            let value = reader
                .values(field, value, &mut place)
                .with_context(|| format!("{}, {}", entry.key, field.label))?;
            record.values.insert(field.id, value);
        }
        // The hash covers the exact text, so an unchanged record gives the same text again.
        if draft.body.as_ref() != Some(&record.canonical()?) {
            // The copy of a type that hasn't moved is for looking at, so it is never ready.
            let ready = entry.ready && !ty.preview;
            server.save(&record, draft.revision, ready, ty.preview)?;
            saved += 1;
        }
    }
    println!(
        "{saved} of {} records changed, saved as drafts",
        entries.len()
    );
    Ok(())
}

fn type_of<'a>(release: &'a Release, entry: &Entry) -> Result<&'a TypeDef> {
    release
        .type_by_name(&entry.type_name)
        .with_context(|| format!("{}: there is no type {}", entry.key, entry.type_name))
}

/// Uploads the types. Records whose values must move to a new field become drafts first, for someone to look at.
pub fn push_types(server: &Server, types: &[TypeDef]) -> Result<()> {
    let stage = server.stage()?;
    let mut old = stage.types.clone();
    let live = stage.live().map_or(&[][..], |l| &l.types);
    let refused = type_changes(&old, types);
    if !refused.is_empty() {
        bail!("{}", refused.join("\n"));
    }
    // A field that is only in the live types was removed in an earlier upload. Its values may still have to move.
    for ty in live {
        match old.iter_mut().find(|t| t.id == ty.id) {
            None => old.push(ty.clone()),
            Some(known) => {
                for field in &ty.fields {
                    if known.field_by_id(field.id).is_none() {
                        known.fields.push(field.clone());
                    }
                }
            }
        }
    }
    let all = stage.everything();
    if !all.filtered.is_empty() {
        bail!(
            "some content is limited to roles you don't have. Someone who sees everything must upload the types"
        );
    }
    let mut moved = 0;
    for record in all.records.values() {
        let Some(next) = converted(&old, types, record).map_err(anyhow::Error::msg)? else {
            continue;
        };
        let draft = server
            .draft_by_key(&record.key)?
            .with_context(|| format!("{} is gone", record.key))?;
        let preview = types.iter().any(|t| t.id == record.type_id && t.preview);
        server.save(&next, draft.revision, false, preview)?;
        moved += 1;
    }
    let changed = server.push_types(types)?;
    println!("{} types uploaded, {changed} changed", types.len());
    if moved > 0 {
        println!("{moved} records changed with them. Look at their drafts, and mark them ready");
    }
    Ok(())
}

struct Reader<'a> {
    types: &'a [TypeDef],
    ids: &'a BTreeMap<String, Uuid>,
    folder: &'a Path,
    server: &'a Server,
}

impl Reader<'_> {
    /// Everything a field holds. `place` says where it is, which gives a list item without an id the same one every time.
    fn values(&self, field: &FieldDef, value: &Value, place: &mut Vec<String>) -> Result<Value> {
        let Some(repeat) = field.repeat else {
            return self.one(field, value, place);
        };
        let rows = value.as_array().context("expected a list")?;
        let mut out = Vec::new();
        for (n, row) in rows.iter().enumerate() {
            place.push(n.to_string());
            let number = || format!("item {}", n + 1);
            out.push(if repeat == Repeat::Table {
                self.one(field, row, place).with_context(number)?
            } else {
                let id = match row.get("id").and_then(Value::as_str) {
                    Some(id) => Uuid::parse_str(id)?,
                    None => {
                        let hash = canonical::sha256(place.join(" ").as_bytes());
                        let bytes = u128::from_str_radix(&hash[..32], 16)?;
                        uuid::Builder::from_random_bytes(bytes.to_be_bytes()).into_uuid()
                    }
                };
                let mut item =
                    json!({ "id": id, "value": self.one(field, row, place).with_context(number)? });
                for name in ["mark", "retired"] {
                    if let Some(value) = row.get(name).filter(|_| field.is_shape()) {
                        item[name] = value.clone();
                    }
                }
                item
            });
            place.pop();
        }
        Ok(Value::Array(out))
    }

    fn one(&self, field: &FieldDef, value: &Value, place: &mut Vec<String>) -> Result<Value> {
        let name = || value.as_str().context("expected a name");
        let record = |value: &Value| {
            let key = value.as_str().context("expected a key")?;
            let id = self.ids.get(key);
            id.with_context(|| format!("there is no record {key}"))
        };
        Ok(match field.kind {
            // Plain text is the English one. An object gives a text per language.
            FieldKind::Text | FieldKind::RichText if field.translated => {
                let mut text = Text::default();
                match value {
                    Value::Object(languages) => {
                        for (language, words) in languages {
                            let words = words.as_str().context("expected text")?;
                            text.text.insert(language.clone(), words.to_string());
                        }
                    }
                    _ => text.set(game_content::SOURCE_LANGUAGE, name()?),
                }
                serde_json::to_value(text)?
            }
            FieldKind::Decimal | FieldKind::Percent => {
                steps(value, field.places.unwrap_or(0).into())?
            }
            // Written in seconds.
            FieldKind::Duration => steps(value, 3)?,
            FieldKind::Enum => {
                let option = field.options.iter().find(|o| value == o.name.as_str());
                json!(
                    option
                        .with_context(|| format!("there is no option {value}"))?
                        .id
                )
            }
            FieldKind::Ref => json!(record(value)?),
            FieldKind::Item if !field.to.is_empty() => {
                json!({ "record": record(&value["record"])?, "item": value["item"] })
            }
            FieldKind::Image => {
                let path = self.folder.join(name()?);
                let bytes =
                    std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                json!(self.server.upload_image(&bytes)?)
            }
            FieldKind::Struct | FieldKind::Variant => {
                let shape = field.shape_in(self.types).context("it has no shape")?;
                let given = value.as_object().context("expected named values")?;
                let case = match value.get("case").and_then(Value::as_str) {
                    Some(name) => {
                        let case = shape.cases.iter().find(|c| c.name == name);
                        Some(case.with_context(|| format!("there is no case {name}"))?)
                    }
                    None if field.kind == FieldKind::Variant => bail!("it doesn't say its case"),
                    None => None,
                };
                let fields = case.map_or(&shape.fields, |c| &c.fields);
                let mut values = serde_json::Map::new();
                for (name, value) in given {
                    if matches!(name.as_str(), "id" | "case" | "mark" | "retired") {
                        continue;
                    }
                    let member = fields.iter().find(|f| &f.name == name);
                    let member = member.with_context(|| format!("there is no value {name}"))?;
                    place.push(member.id.to_string());
                    let value = self
                        .values(member, value, place)
                        .with_context(|| member.label.clone())?;
                    place.pop();
                    values.insert(member.id.to_string(), value);
                }
                match case {
                    Some(case) => json!({ "case": case.id, "values": values }),
                    None => Value::Object(values),
                }
            }
            _ => value.clone(),
        })
    }
}

/// A written number as a whole number of its last decimal place.
fn steps(value: &Value, places: u32) -> Result<Value> {
    let number = value.as_f64().context("expected a number")?;
    let scaled = number * f64::from(10_u32.pow(places));
    if (scaled - scaled.round()).abs() > 1e-4 {
        bail!("{number} has more than {places} decimal places");
    }
    Ok(json!(scaled.round() as i64))
}
