//! Type changes: which ones are safe, and moving stored values into the fields that replace theirs.

use crate::canonical::sha256;
use crate::check::{elements, uuid_of};
use crate::types::{Convert, FieldDef, FieldKind, Repeat, TypeDef};
use crate::{Record, SOURCE_LANGUAGE, Text};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Why `new` can't follow `old`: a field that would read its stored values differently. Such a field needs a new id, and
/// `from` to say where its values come from.
pub fn type_changes(old: &[TypeDef], new: &[TypeDef]) -> Vec<String> {
    let mut out = Vec::new();
    let before = |id: Uuid| {
        let mut fields = old.iter().flat_map(TypeDef::all_fields);
        fields.find(|f| f.id == id)
    };
    for ty in new {
        for field in ty.all_fields() {
            let Some(was) = before(field.id) else {
                continue;
            };
            let list = |f: &FieldDef| f.repeat.map(|r| r == Repeat::Table);
            let part = |f: &FieldDef| {
                let shape = f.shape_in(if std::ptr::eq(f, was) { old } else { new });
                shape.map(|s| s.id)
            };
            if was.kind != field.kind
                || list(was) != list(field)
                || was.translated != field.translated
                || was.places != field.places
                || was.to.is_empty() != field.to.is_empty()
                || part(was) != part(field)
            {
                out.push(format!(
                    "{}: {}: it holds another kind of value now. Give it a new id, and say where its values come from \
                     with from = {{ field = \"{}\" }}",
                    ty.name, field.name, field.id
                ));
            }
        }
    }
    out
}

/// `record` with the values of its new fields taken from the ones they replace. None when there is nothing to move. `old`
/// describes the fields that are gone. A value the new types no longer have is dropped once it was moved.
pub fn converted(
    old: &[TypeDef],
    new: &[TypeDef],
    record: &Record,
) -> Result<Option<Record>, String> {
    let Some(ty) = new.iter().find(|t| t.id == record.type_id) else {
        return Ok(None);
    };
    let mut out = record.clone();
    let mut moved = Vec::new();
    for field in &ty.fields {
        if record.values.contains_key(&field.id) {
            continue;
        }
        let place = |text: String| format!("{}, {}: {text}", record.key, field.label);
        if let Some(value) = arriving(old, record, field, &mut moved).map_err(place)? {
            out.values.insert(field.id, value);
        } else if field.kind == FieldKind::Struct && field.repeat.is_none() {
            let mut inside = Map::new();
            for member in field.shape_in(new).into_iter().flat_map(|s| &s.fields) {
                if let Some(value) = arriving(old, record, member, &mut moved).map_err(place)? {
                    inside.insert(member.id.to_string(), value);
                }
            }
            if !inside.is_empty() {
                out.values.insert(field.id, Value::Object(inside));
            }
        }
    }
    for id in moved {
        if ty.field_by_id(id).is_none() {
            out.values.remove(&id);
            // What was hidden stays hidden: its mark and its role limit move along.
            let limit = out.limits.remove(&id);
            if let Some(mark) = out.marks.remove(&id) {
                for field in ty.fields.iter().filter(|f| out.values.contains_key(&f.id)) {
                    let direct = field.from.as_ref().is_some_and(|f| f.field == id);
                    let inside = field
                        .shape_in(new)
                        .into_iter()
                        .flat_map(|s| &s.fields)
                        .any(|m| m.from.as_ref().is_some_and(|f| f.field == id));
                    if direct || inside {
                        out.marks.entry(field.id).or_insert(mark);
                        if let Some(limit) = &limit {
                            out.limits.entry(field.id).or_insert(limit.clone());
                        }
                    }
                }
            }
        }
    }
    Ok((out != *record).then_some(out))
}

/// The value `field` takes from the one it replaces, if the record has that one.
fn arriving(
    old: &[TypeDef],
    record: &Record,
    field: &FieldDef,
    moved: &mut Vec<Uuid>,
) -> Result<Option<Value>, String> {
    let Some(from) = &field.from else {
        return Ok(None);
    };
    let Some(value) = record.values.get(&from.field).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let was = old
        .iter()
        .find(|t| t.id == record.type_id)
        .and_then(|t| t.field_by_id(from.field))
        .ok_or("the field it replaces isn't known any more")?;
    moved.push(from.field);
    let value = match (was.is_list(), field.is_list()) {
        _ if was.repeat == Some(Repeat::Table) || field.repeat == Some(Repeat::Table) => {
            if was.repeat != field.repeat {
                return Err("a table can only come from a table".into());
            }
            let rows = elements(value).iter();
            rows.map(|row| one(was, field, row, from.convert))
                .collect::<Result<_, _>>()?
        }
        (false, false) => one(was, field, value, from.convert)?,
        (false, true) => {
            // The same record always gets the same item id, so converting twice changes nothing.
            let id = item_id(record.id, field.id);
            json!([{ "id": id, "value": one(was, field, value, from.convert)? }])
        }
        (true, true) => {
            let mut items = value.clone();
            for item in items.as_array_mut().into_iter().flatten() {
                item["value"] = one(was, field, &item["value"], from.convert)?;
            }
            items
        }
        (true, false) if from.convert == Some(Convert::First) => match elements(value).first() {
            Some(item) => one(was, field, &item["value"], None)?,
            None => return Ok(None),
        },
        (true, false) => {
            return Err("a list has more than one value; choose convert = \"first\"".into());
        }
    };
    Ok(Some(value))
}

fn item_id(record: Uuid, field: Uuid) -> Uuid {
    let hash = sha256(format!("{record} {field}").as_bytes());
    let number = u128::from_str_radix(&hash[..32], 16).unwrap_or_default();
    uuid::Builder::from_random_bytes(number.to_be_bytes()).into_uuid()
}

fn places(field: &FieldDef) -> u32 {
    field.places.map_or(0, u32::from)
}

fn one(
    was: &FieldDef,
    field: &FieldDef,
    value: &Value,
    convert: Option<Convert>,
) -> Result<Value, String> {
    use FieldKind::{DateTime, Decimal, Duration, Integer, Percent, RichText, Text as Line};
    let plain = |f: &FieldDef| matches!(f.kind, Integer | Decimal | Percent);
    if plain(was) && plain(field) {
        let number = value.as_i64().ok_or("the old value isn't a number")?;
        let (before, after) = (places(was), places(field));
        if after >= before {
            let scaled = number.checked_mul(10_i64.pow(after - before));
            return scaled.map(Value::from).ok_or("it is too large".into());
        }
        if convert != Some(Convert::Round) {
            return Err("it would lose decimals; choose convert = \"round\"".into());
        }
        let unit = 10_i64.pow(before - after);
        let half = if number < 0 { -unit / 2 } else { unit / 2 };
        return Ok(json!((number + half) / unit));
    }
    if plain(was) && field.kind == Duration {
        let number = value.as_i64().ok_or("the old value isn't a number")?;
        let unit = match convert {
            Some(Convert::Seconds) => 1000,
            Some(Convert::Minutes) => 60_000,
            _ => return Err("choose convert = \"seconds\" or \"minutes\"".into()),
        };
        let scaled = number.checked_mul(unit).ok_or("it is too large")?;
        return Ok(json!(scaled / 10_i64.pow(places(was))));
    }
    if was.is_text() && field.is_text() && !(was.kind == RichText && field.kind == Line) {
        return match (was.translated, field.translated) {
            (false, true) => {
                let mut text = Text::default();
                text.set(
                    SOURCE_LANGUAGE,
                    value.as_str().ok_or("the old value isn't text")?,
                );
                serde_json::to_value(text).map_err(|e| e.to_string())
            }
            (true, false) if convert == Some(Convert::English) => {
                let text = Text::from_value(value).ok_or("the old value isn't text")?;
                Ok(json!(text.get(SOURCE_LANGUAGE).unwrap_or_default()))
            }
            (true, false) => Err("it would lose translations; choose convert = \"english\"".into()),
            _ => Ok(value.clone()),
        };
    }
    let same = match (was.kind, field.kind) {
        (FieldKind::Enum, FieldKind::Enum) => {
            let id = uuid_of(value);
            field.options.iter().any(|o| Some(o.id) == id)
        }
        (FieldKind::Struct | FieldKind::Variant, _) => {
            was.kind == field.kind && was.shape == field.shape
        }
        (DateTime | Duration | FieldKind::Boolean | FieldKind::Colour | FieldKind::Formula, _) => {
            was.kind == field.kind
        }
        (FieldKind::Image | FieldKind::Ref | FieldKind::Item | FieldKind::Blocks, _) => {
            was.kind == field.kind
        }
        _ => false,
    };
    if same {
        Ok(value.clone())
    } else {
        Err("there is no safe way to turn the old value into the new one".into())
    }
}
