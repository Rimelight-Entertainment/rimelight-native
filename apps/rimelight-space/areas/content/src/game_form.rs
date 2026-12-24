//! The form of one game content record: the values someone is editing, and the rows the window draws for them.
//!
//! The form keeps the values as they are stored and changes them in place, so a part of a part is no different from a plain
//! field. Each row knows its [`Path`]. Something typed that doesn't fit, such as letters in a number, stays as it is, and the
//! same checks as everywhere else say what is wrong with it.
//!
//! It shows one language at a time: English with every field, or a translation with the translated texts only.

use game_content::{
    Class, FieldDef, FieldKind, MAX_INTEGER, Mark, Record, Release, Repeat, Roles, SOURCE_LANGUAGE,
    Text, TypeDef, case_of, elements, number_digits, number_typed,
};
use serde_json::{Value, json};
use space_client::game_content::GameRecord;
use space_proto::people::role_name;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Texts longer than this get a box with several lines.
const LONG_TEXT: u32 = 100;
/// The most characters of an item's summary.
const SUMMARY: usize = 90;

/// The languages texts can be written in, English first.
pub const LANGUAGES: [(&str, &str); 3] = [
    (SOURCE_LANGUAGE, "English"),
    ("pt-BR", "Portuguese (Brazil)"),
    ("es", "Spanish"),
];

/// What the form can show of the record, as (value, label). The first one is the form itself. Only a formula can be tried, and
/// only a curve has a chart.
pub const PLACES: [(&str, &str); 5] = [
    ("", "Edit"),
    ("try", "Try it"),
    ("chart", "Chart"),
    ("wiki", "Preview: wiki"),
    ("game", "Preview: Compendium"),
];

/// One step from a record to a value inside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Field(Uuid),
    /// An item of a list, by its id.
    Item(Uuid),
    /// A row of a table, counted from 0.
    Row(usize),
}

pub type Path = Vec<Step>;
type Values = BTreeMap<Uuid, Value>;

fn id_of(item: &Value) -> Option<Uuid> {
    Uuid::parse_str(item.get("id")?.as_str()?).ok()
}

/// The value at `path`.
fn get<'a>(values: &'a Values, path: &[Step]) -> Option<&'a Value> {
    let [Step::Field(first), rest @ ..] = path else {
        return None;
    };
    let mut at = values.get(first)?;
    for step in rest {
        at = match step {
            Step::Field(id) => at.get("values").unwrap_or(at).get(id.to_string())?,
            Step::Item(id) => &elements(at).iter().find(|i| id_of(i) == Some(*id))?["value"],
            Step::Row(n) => at.get(n)?,
        };
    }
    Some(at).filter(|v| !v.is_null())
}

/// The place of the value at `path`. Parts on the way that don't exist yet are made.
fn slot<'a>(values: &'a mut Values, path: &[Step]) -> Option<&'a mut Value> {
    let [Step::Field(first), rest @ ..] = path else {
        return None;
    };
    let mut at = values.entry(*first).or_insert(Value::Null);
    for step in rest {
        at = match step {
            Step::Field(id) => {
                let part = if at.get("case").is_some() {
                    &mut at["values"]
                } else {
                    at
                };
                if part.is_null() {
                    *part = json!({});
                }
                part.as_object_mut()?
                    .entry(id.to_string())
                    .or_insert(Value::Null)
            }
            Step::Item(id) => {
                let mut items = at.as_array_mut()?.iter_mut();
                items.find(|i| id_of(i) == Some(*id))?.get_mut("value")?
            }
            Step::Row(n) => at.as_array_mut()?.get_mut(*n)?,
        };
    }
    Some(at)
}

fn put(values: &mut Values, path: &[Step], value: Option<Value>) {
    if let Some(value) = value {
        if let Some(place) = slot(values, path) {
            *place = value;
        }
        return;
    }
    match path {
        [] => {}
        [Step::Field(only)] => drop(values.remove(only)),
        [outer @ .., Step::Field(id)] if get(values, outer).is_some() => {
            if let Some(part) = slot(values, outer) {
                let part = if part.get("case").is_some() {
                    &mut part["values"]
                } else {
                    part
                };
                if let Some(part) = part.as_object_mut() {
                    part.remove(&id.to_string());
                }
            }
        }
        [.., Step::Field(_)] => {}
        _ => {
            if let Some(place) = slot(values, path) {
                *place = Value::Null;
            }
        }
    }
}

/// How the form draws a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    /// A heading with rows of its own below it.
    Group,
    Line,
    Lines,
    Switch,
    Colour,
    Choice,
    Image,
    /// The text of a page, which has a screen of its own.
    Page,
}

/// What the buttons of a row can do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Actions {
    pub add: bool,
    pub remove: bool,
    pub up: bool,
    pub down: bool,
    pub retire: bool,
    /// Whether who it is shown to can be set for it alone.
    pub mark: bool,
    /// Whether it can be limited to roles.
    pub roles: bool,
}

/// A role in the choice of who may see something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleChoice {
    pub key: String,
    pub name: String,
    pub chosen: bool,
}

/// One row of the form.
#[derive(Debug, Clone, PartialEq)]
pub struct GameField {
    pub label: String,
    pub help: String,
    pub control: Control,
    pub value: String,
    pub required: bool,
    /// The choices of a [`Control::Choice`], as (value, label).
    pub options: Vec<(String, String)>,
    pub error: String,
    /// The English changed since this was translated, so someone has to look at it.
    pub check: bool,
    /// How many groups it sits in.
    pub depth: usize,
    /// Whether a group shows its rows. None when it can't be folded.
    pub open: Option<bool>,
    pub retired: bool,
    /// One of [`crate::game::MARKS`].
    pub mark: &'static str,
    /// The roles it is limited to, as a sentence. Empty when it isn't.
    pub limited: String,
    /// The roles to choose from, while someone is choosing.
    pub roles: Vec<RoleChoice>,
    pub actions: Actions,
}

impl GameField {
    fn new(label: String, control: Control, depth: usize) -> Self {
        Self {
            label,
            help: String::new(),
            control,
            value: String::new(),
            required: false,
            options: Vec::new(),
            error: String::new(),
            check: false,
            depth,
            open: None,
            retired: false,
            mark: "",
            limited: String::new(),
            roles: Vec::new(),
            actions: Actions::default(),
        }
    }
}

/// A row and what it edits.
#[derive(Debug, Clone)]
pub(crate) struct Row<'a> {
    pub path: Path,
    /// The field its value is for. None for the heading of an item.
    pub field: &'a FieldDef,
    pub kind: RowKind,
    pub shown: GameField,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    Value,
    /// Every number of a list or table, one per line.
    Numbers,
    /// Which case a variant has.
    Case,
    /// The heading of a list, a table or a struct.
    Heading,
    /// The heading of an item that is a part.
    Item,
}

/// The open form.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Form {
    pub type_id: Uuid,
    /// The record as it was opened, and the number of its last save. None while the record is new: the server hasn't given it
    /// an id yet.
    pub record: Option<(Record, i64)>,
    /// Whether players have a version of it.
    pub live: bool,
    pub key: String,
    pub ready: bool,
    pub needs_build: bool,
    pub retired: bool,
    pub used_by_code: bool,
    pub mark: Option<Mark>,
    pub marks: BTreeMap<Uuid, Mark>,
    /// The roles the record and its fields are limited to.
    pub roles: Roles,
    limits: BTreeMap<Uuid, Roles>,
    /// The fields and list items the person can't see.
    pub hidden: BTreeSet<Uuid>,
    /// The roles there are.
    pub known_roles: Vec<String>,
    /// The rows whose roles are being chosen.
    choosing: BTreeSet<Path>,
    /// The language on screen.
    pub language: String,
    /// One of [`PLACES`].
    pub place: &'static str,
    /// What is typed for each input of a formula, to try it.
    pub trial: Vec<String>,
    pub values: Values,
    /// The translations someone looked at and kept as they are.
    confirmed: BTreeSet<(Path, String)>,
    /// The items whose rows show.
    unfolded: BTreeSet<Path>,
}

/// What a row's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Fold,
    Add,
    Remove,
    Up,
    Down,
    Retire,
    /// The next one of everyone, not listed and staff only.
    Mark,
    /// Shows or hides the choice of roles.
    Roles,
}

impl Action {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "fold" => Self::Fold,
            "add" => Self::Add,
            "remove" => Self::Remove,
            "up" => Self::Up,
            "down" => Self::Down,
            "retire" => Self::Retire,
            "mark" => Self::Mark,
            "roles" => Self::Roles,
            _ => return None,
        })
    }
}

fn next_mark(mark: Option<Mark>) -> Option<Mark> {
    match mark {
        None => Some(Mark::NotListed),
        Some(Mark::NotListed) => Some(Mark::Internal),
        Some(Mark::Internal) => None,
    }
}

fn item_mark(item: &Value) -> Option<Mark> {
    serde_json::from_value(item.get("mark")?.clone()).ok()
}

fn item_roles(item: &Value) -> Roles {
    let roles = item.get("roles").cloned().unwrap_or_default();
    serde_json::from_value(roles).unwrap_or_default()
}

/// Which roles see something, as a sentence.
fn limited_to(roles: &Roles) -> String {
    let names: Vec<&str> = roles.iter().map(|r| role_name(r)).collect();
    match names.as_slice() {
        [] => String::new(),
        names => format!("Only for: {}", names.join(", ")),
    }
}

fn toggle(roles: &mut Roles, role: &str) {
    if !roles.remove(role) {
        roles.insert(role.to_string());
    }
}

/// Whether a field has translated text, itself or in its parts.
fn has_text(types: &[TypeDef], field: &FieldDef, seen: &mut Vec<Uuid>) -> bool {
    let Some(shape) = field.shape_in(types).filter(|_| field.is_shape()) else {
        return field.translated || field.kind == FieldKind::Blocks;
    };
    if seen.contains(&shape.id) {
        return false;
    }
    seen.push(shape.id);
    shape.all_fields().any(|f| has_text(types, f, seen))
}

/// A single value as the form shows it.
fn shown(field: &FieldDef, value: Option<&Value>, language: &str) -> String {
    match value.or(field.default.as_ref()) {
        None | Some(Value::Null) => String::new(),
        Some(value) if field.translated => Text::from_value(value)
            .and_then(|t| t.text.get(language).cloned())
            .unwrap_or_default(),
        Some(Value::String(text)) => text.clone(),
        Some(value) if field.is_number() => value
            .as_i64()
            .map_or_else(|| value.to_string(), |n| number_digits(field, n)),
        // An item of another record.
        Some(Value::Object(link)) => {
            let part = |name: &str| link.get(name).and_then(Value::as_str).unwrap_or_default();
            format!("{} {}", part("record"), part("item"))
        }
        Some(value) => value.to_string(),
    }
}

/// What is typed or chosen, as the value to store. Text that isn't a number stays text, so the check names it.
fn stored(field: &FieldDef, typed: &str) -> Option<Value> {
    let typed = typed.trim();
    if typed.is_empty() {
        return None;
    }
    Some(match field.kind {
        _ if field.is_number() => {
            number_typed(field, typed).map_or_else(|| json!(typed), |n| json!(n))
        }
        FieldKind::Boolean => json!(typed == "true"),
        FieldKind::Colour => json!(typed.to_lowercase()),
        FieldKind::Item if !field.to.is_empty() => match typed.split_once(' ') {
            Some((record, item)) => json!({ "record": record, "item": item }),
            None => json!(typed),
        },
        _ => json!(typed),
    })
}

fn new_item(value: Value) -> Value {
    json!({ "id": Uuid::new_v4(), "value": value })
}

/// The numbers of a box with one on each line. The items of a list keep their ids, in order.
fn stored_numbers(field: &FieldDef, typed: &str, old: Option<&Value>) -> Option<Value> {
    let numbers = typed
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(|word| stored(field, word));
    let rows: Vec<Value> = if field.is_list() {
        let mut old = old.map_or(&[][..], elements).iter();
        numbers
            .map(|number| {
                let mut item = old.next().cloned().unwrap_or_else(|| new_item(Value::Null));
                item["value"] = number;
                item
            })
            .collect()
    } else {
        numbers.collect()
    };
    (!rows.is_empty()).then_some(Value::Array(rows))
}

fn label_of(field: &FieldDef) -> String {
    let unit = match field.kind {
        FieldKind::Duration => "seconds",
        FieldKind::Percent => "%",
        _ => &field.unit,
    };
    if unit.is_empty() {
        field.label.clone()
    } else {
        format!("{} ({unit})", field.label)
    }
}

impl Form {
    pub fn new(ty: &TypeDef, stored: Option<(Record, &GameRecord)>) -> Self {
        let row = stored.as_ref().map(|(_, row)| *row);
        let record = stored.as_ref().map(|(record, _)| record);
        Self {
            type_id: ty.id,
            key: record.map_or(format!("{}.", ty.key), |r| r.key.clone()),
            live: row.is_some_and(|r| r.live),
            ready: row.is_some_and(|r| r.ready),
            needs_build: row.is_some_and(|r| r.needs_build),
            retired: record.is_some_and(|r| r.retired),
            used_by_code: record.is_some_and(|r| r.used_by_code),
            // A page is shown to staff only until someone publishes it.
            mark: match record {
                None if ty.class == Class::Page => Some(Mark::Internal),
                record => record.and_then(|r| r.mark),
            },
            marks: record.map(|r| r.marks.clone()).unwrap_or_default(),
            roles: record.map(|r| r.roles.clone()).unwrap_or_default(),
            limits: record.map(|r| r.limits.clone()).unwrap_or_default(),
            hidden: row.map(|r| r.hidden.clone()).unwrap_or_default(),
            known_roles: Vec::new(),
            choosing: BTreeSet::new(),
            values: record.map(|r| r.values.clone()).unwrap_or_default(),
            language: SOURCE_LANGUAGE.to_string(),
            place: "",
            trial: Vec::new(),
            confirmed: BTreeSet::new(),
            unfolded: BTreeSet::new(),
            record: stored.map(|(record, row)| (record, row.revision)),
        }
    }

    /// Changes one number of a list, to the nearest one its field can hold.
    pub fn put_number(&mut self, field: &FieldDef, index: usize, number: f64) {
        let list = self.values.get_mut(&field.id);
        let item = list.and_then(|v| v.as_array_mut()?.get_mut(index));
        if let Some(item) = item {
            let unit = 10_f64.powi(field.places.unwrap_or(0).into());
            let number = (number * unit).round() as i64;
            let low = field.min.unwrap_or(-MAX_INTEGER);
            let high = field.max.unwrap_or(MAX_INTEGER);
            item["value"] = json!(number.clamp(low, high));
        }
    }

    /// The record with what is typed.
    pub fn filled(&self, mut record: Record) -> Record {
        record.key = self.key.trim().to_string();
        record.retired = self.retired;
        record.used_by_code = self.used_by_code;
        record.mark = self.mark;
        record.marks.clone_from(&self.marks);
        record.roles.clone_from(&self.roles);
        record.limits.clone_from(&self.limits);
        record.values.clone_from(&self.values);
        record
    }

    /// Whether something was changed since the form was opened.
    pub fn changed(&self) -> bool {
        self.record
            .as_ref()
            .is_none_or(|(record, _)| self.filled(record.clone()) != *record)
    }

    fn opened(&self, path: &[Step]) -> Option<&Value> {
        get(&self.record.as_ref()?.0.values, path)
    }

    /// Stores what is typed or chosen in a row. Returns whether the form has other rows now.
    pub fn set(&mut self, row: &RowAt, typed: &str) -> bool {
        let old = get(&self.values, &row.path);
        match row.kind {
            RowKind::Heading | RowKind::Item => return false,
            // It is written on its own screen.
            RowKind::Value if row.field.kind == FieldKind::Blocks => return false,
            RowKind::Numbers => {
                let value = stored_numbers(&row.field, typed, old);
                put(&mut self.values, &row.path, value);
            }
            RowKind::Case => {
                if old.and_then(|v| v["case"].as_str()).unwrap_or_default() == typed {
                    return false;
                }
                let value = match typed {
                    "" => None,
                    case => Some(json!({ "case": case, "values": {} })),
                };
                // The item stays when its case is cleared.
                put(&mut self.values, &row.path, value);
                return true;
            }
            RowKind::Value if row.field.translated => {
                let mut text = old
                    .or(row.field.default.as_ref())
                    .and_then(Text::from_value)
                    .unwrap_or_default();
                let typed = typed.trim_end().to_string();
                text.text.insert(self.language.clone(), typed);
                self.settle(&row.path, text);
            }
            RowKind::Value => {
                // A value that still shows the field's default isn't stored, so a later change of the default reaches it.
                if old.is_none() && typed == shown(&row.field, None, SOURCE_LANGUAGE) {
                    return false;
                }
                let value = stored(&row.field, typed);
                put(&mut self.values, &row.path, value);
            }
        }
        false
    }

    /// Stores the texts of a translated field. English comes first: a change there marks the translations to be checked, and
    /// those changed or confirmed since the form was opened are cleared again.
    fn settle(&mut self, path: &Path, now: Text) {
        let mut text = self
            .opened(path)
            .and_then(Text::from_value)
            .unwrap_or_default();
        for (language, _) in LANGUAGES {
            let typed = now.text.get(language).map_or("", String::as_str);
            let confirmed = self
                .confirmed
                .contains(&(path.clone(), language.to_string()));
            if confirmed || typed != text.text.get(language).map_or("", String::as_str) {
                text.set(language, typed);
            }
        }
        let value = (!text.text.is_empty()).then(|| json!(text));
        put(&mut self.values, path, value);
    }

    /// The person looked at a translation whose English changed, and it is still right.
    pub fn confirm(&mut self, row: &RowAt) {
        self.confirmed
            .insert((row.path.clone(), self.language.clone()));
        if let Some(text) = get(&self.values, &row.path).and_then(Text::from_value) {
            self.settle(&row.path, text);
        }
    }

    /// Does what a row's button says.
    pub fn act(&mut self, row: &RowAt, action: Action) {
        let last = row.path.last().copied();
        match action {
            Action::Fold => {
                if !self.unfolded.remove(&row.path) {
                    self.unfolded.insert(row.path.clone());
                }
            }
            Action::Add if row.field.is_list() => {
                let value = if row.field.is_shape() {
                    json!({})
                } else {
                    Value::Null
                };
                let item = new_item(value);
                let id = id_of(&item).unwrap_or_default();
                if let Some(list) = slot(&mut self.values, &row.path) {
                    if !list.is_array() {
                        *list = json!([]);
                    }
                    if let Some(items) = list.as_array_mut() {
                        items.push(item);
                    }
                }
                let mut path = row.path.clone();
                path.push(Step::Item(id));
                self.unfolded.insert(path);
            }
            Action::Add => {
                let value = match row.field.levels {
                    Some(levels) => Value::Array(vec![json!({}); levels.count()]),
                    None => json!({}),
                };
                put(&mut self.values, &row.path, Some(value));
            }
            Action::Remove => match last {
                Some(Step::Item(id)) => {
                    let list = slot(&mut self.values, &row.path[..row.path.len() - 1]);
                    if let Some(items) = list.and_then(Value::as_array_mut) {
                        items.retain(|i| id_of(i) != Some(id));
                    }
                }
                _ => put(&mut self.values, &row.path, None),
            },
            Action::Up | Action::Down => {
                let Some(Step::Item(id)) = last else { return };
                let list = slot(&mut self.values, &row.path[..row.path.len() - 1]);
                let Some(items) = list.and_then(Value::as_array_mut) else {
                    return;
                };
                let Some(at) = items.iter().position(|i| id_of(i) == Some(id)) else {
                    return;
                };
                let other = if action == Action::Up {
                    at.checked_sub(1)
                } else {
                    Some(at + 1).filter(|n| *n < items.len())
                };
                if let Some(other) = other {
                    items.swap(at, other);
                }
            }
            Action::Retire => self.change_item(&row.path, |item| {
                if item.remove("retired").is_none() {
                    item.insert("retired".into(), json!(true));
                }
            }),
            Action::Mark => match row.path.as_slice() {
                [Step::Field(id)] => {
                    // Only something for staff can be limited to roles.
                    self.limits.remove(id);
                    match next_mark(self.marks.get(id).copied()) {
                        Some(mark) => drop(self.marks.insert(*id, mark)),
                        None => drop(self.marks.remove(id)),
                    }
                }
                _ => self.change_item(&row.path, |item| {
                    let old = item_mark(&Value::Object(item.clone()));
                    item.remove("roles");
                    match next_mark(old) {
                        Some(mark) => drop(item.insert("mark".into(), json!(mark))),
                        None => drop(item.remove("mark")),
                    }
                }),
            },
            Action::Roles => {
                if !self.choosing.remove(&row.path) {
                    self.choosing.insert(row.path.clone());
                }
            }
        }
    }

    /// Who the whole record is shown to.
    pub fn set_mark(&mut self, mark: Option<Mark>) {
        self.mark = mark;
        if mark != Some(Mark::Internal) {
            self.roles.clear();
        }
    }

    /// Adds a role to the ones a row, or the whole record, is limited to, or takes it away.
    pub fn toggle_role(&mut self, row: Option<&RowAt>, role: &str) {
        match row.map(|r| r.path.as_slice()) {
            None => toggle(&mut self.roles, role),
            Some([Step::Field(id)]) => {
                let roles = self.limits.entry(*id).or_default();
                toggle(roles, role);
                if roles.is_empty() {
                    self.limits.remove(id);
                }
            }
            Some(path) => self.change_item(path, |item| {
                let mut roles = item_roles(&Value::Object(item.clone()));
                toggle(&mut roles, role);
                match roles.is_empty() {
                    true => drop(item.remove("roles")),
                    false => drop(item.insert("roles".into(), json!(roles))),
                }
            }),
        }
    }

    /// The choice of roles for something that is limited to `chosen`.
    pub fn role_choices(&self, chosen: &Roles) -> Vec<RoleChoice> {
        let gone = chosen.iter().filter(|r| !self.known_roles.contains(r));
        let choice = |key: &String| RoleChoice {
            key: key.clone(),
            name: role_name(key).to_string(),
            chosen: chosen.contains(key),
        };
        self.known_roles.iter().chain(gone).map(choice).collect()
    }

    /// Shows a row's mark and roles, and lets them be changed.
    fn show_access(&self, row: &mut GameField, path: &Path, mark: Option<Mark>, roles: &Roles) {
        row.mark = crate::game::mark_value(mark);
        row.limited = limited_to(roles);
        row.actions.roles = row.actions.mark && mark == Some(Mark::Internal);
        if row.actions.roles && self.choosing.contains(path) {
            row.roles = self.role_choices(roles);
        }
    }

    fn change_item(
        &mut self,
        path: &[Step],
        change: impl FnOnce(&mut serde_json::Map<String, Value>),
    ) {
        let [list @ .., Step::Item(id)] = path else {
            return;
        };
        let items = slot(&mut self.values, list).and_then(Value::as_array_mut);
        let item = items.and_then(|items| items.iter_mut().find(|i| id_of(i) == Some(*id)));
        if let Some(item) = item.and_then(Value::as_object_mut) {
            change(item);
        }
    }

    /// The rows on screen. `errors` are by field of the record.
    pub fn rows<'a>(
        &self,
        release: &'a Release,
        ty: &'a TypeDef,
        errors: &BTreeMap<Uuid, String>,
    ) -> Vec<Row<'a>> {
        let mut out = Drawing {
            form: self,
            release,
            english: self.language == SOURCE_LANGUAGE,
            rows: Vec::new(),
        };
        for field in &ty.fields {
            let first = out.rows.len();
            let path = vec![Step::Field(field.id)];
            let none = Roles::new();
            let roles = self.limits.get(&field.id).unwrap_or(&none);
            if self.hidden.contains(&field.id) {
                let mut row = GameField::new(label_of(field), Control::Group, 0);
                row.help = "It has a value, but you don't have a role that sees it.".into();
                row.limited = limited_to(roles);
                out.push(&path, field, RowKind::Heading, row);
                continue;
            }
            out.field(field, path.clone(), 0);
            if let Some(row) = out.rows.get_mut(first) {
                row.shown.error = errors.get(&field.id).cloned().unwrap_or_default();
                row.shown.actions.mark = out.english;
                let mark = self.marks.get(&field.id).copied();
                self.show_access(&mut row.shown, &path, mark, roles);
            }
        }
        out.rows
    }

    /// What the row at `index` edits.
    pub fn row_at(&self, release: &Release, index: i32) -> Option<RowAt> {
        let ty = release.type_by_id(self.type_id)?;
        let mut rows = self.rows(release, ty, &BTreeMap::new());
        let index = usize::try_from(index).ok().filter(|i| *i < rows.len())?;
        let row = rows.swap_remove(index);
        Some(RowAt {
            path: row.path,
            field: row.field.clone(),
            kind: row.kind,
        })
    }

    /// The image rows on screen that have an image, as (index, hash).
    pub fn images(&self, release: &Release) -> Vec<(usize, String)> {
        let Some(ty) = release.type_by_id(self.type_id) else {
            return Vec::new();
        };
        let rows = self.rows(release, ty, &BTreeMap::new());
        rows.into_iter()
            .enumerate()
            .filter(|(_, r)| r.shown.control == Control::Image && !r.shown.value.is_empty())
            .map(|(i, r)| (i, r.shown.value))
            .collect()
    }

    /// Puts an uploaded image in a row, wherever that row is by now.
    pub fn set_image(&mut self, path: &Path, hash: &str) {
        put(&mut self.values, path, Some(json!(hash)));
    }
}

/// What one row edits, apart from the release it was drawn from.
#[derive(Debug, Clone)]
pub(crate) struct RowAt {
    pub path: Path,
    field: FieldDef,
    kind: RowKind,
}

/// A column of the grid.
#[derive(Debug, Clone, PartialEq)]
pub struct GridColumn {
    pub label: String,
    /// What fits in it.
    pub help: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GridCell {
    pub text: String,
    pub changed: bool,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GridRow {
    pub key: String,
    pub cells: Vec<GridCell>,
}

/// Every record of a type at once, with a column for each field that fits in a cell. Texts are in English. Each row is a
/// [`Form`], so a cell stores exactly what the same words in the form would.
pub(crate) struct Grid {
    pub fields: Vec<FieldDef>,
    /// The choices of each column, as (value, text). Two with the same name go by their key.
    choices: Vec<Vec<(String, String)>>,
    pub rows: Vec<Form>,
    /// What the rows held before each change.
    undo: Vec<Vec<(usize, Values)>>,
    /// Whether the changed records are marked ready when they are saved.
    pub ready: bool,
}

/// The most problems named in one message.
const NAMED: usize = 3;

/// The first few problems, as one message.
pub(crate) fn few(mut problems: Vec<String>) -> String {
    let more = problems.len().saturating_sub(NAMED);
    problems.truncate(NAMED);
    if more > 0 {
        problems.push(format!("And {more} more"));
    }
    problems.join(". ")
}

impl Grid {
    pub fn new(release: &Release, ty: &TypeDef, rows: Vec<Form>) -> Self {
        let fits = |field: &&FieldDef| {
            use FieldKind::*;
            let kinds = [
                Text, Integer, Decimal, Percent, Duration, DateTime, Boolean, Colour, Enum, Ref,
            ];
            field.repeat.is_none() && kinds.contains(&field.kind)
        };
        let fields: Vec<FieldDef> = ty.fields.iter().filter(fits).cloned().collect();
        let choices = |field: &FieldDef| -> Vec<(String, String)> {
            let Some(form) = rows.first() else {
                return Vec::new();
            };
            let drawing = Drawing {
                form,
                release,
                english: true,
                rows: Vec::new(),
            };
            let all = drawing.options(field, true);
            let same = |name: &str| all.iter().filter(|(_, n)| same_words(n, name)).count() > 1;
            all.iter()
                .map(|(value, name)| {
                    let key = Uuid::parse_str(value)
                        .ok()
                        .and_then(|id| Some(release.records.get(&id)?.key.clone()));
                    let text = key.filter(|_| same(name)).unwrap_or_else(|| name.clone());
                    (value.clone(), text)
                })
                .collect()
        };
        Self {
            choices: fields.iter().map(choices).collect(),
            fields,
            rows,
            undo: Vec::new(),
            ready: false,
        }
    }

    /// The names of a column's choices.
    pub fn choices(&self, column: usize) -> Vec<&str> {
        self.choices[column]
            .iter()
            .map(|(_, t)| t.as_str())
            .collect()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// The rows with changes, by their place.
    pub fn changed(&self) -> Vec<usize> {
        let rows = self.rows.iter().enumerate();
        rows.filter(|(_, f)| f.changed()).map(|(n, _)| n).collect()
    }

    /// The records with changes, as they would be saved.
    pub fn records(&self) -> Vec<Record> {
        self.changed()
            .into_iter()
            .filter_map(|n| self.record(n))
            .collect()
    }

    pub fn record(&self, row: usize) -> Option<Record> {
        let form = self.rows.get(row)?;
        Some(form.filled(form.record.as_ref()?.0.clone()))
    }

    /// What a cell shows, which can be pasted back.
    fn text(&self, row: usize, column: usize) -> String {
        let (form, field) = (&self.rows[row], &self.fields[column]);
        if form.hidden.contains(&field.id) {
            return String::new();
        }
        let shown = shown(field, form.values.get(&field.id), SOURCE_LANGUAGE);
        match field.kind {
            FieldKind::Boolean if shown == "true" => "Yes".into(),
            FieldKind::Boolean if shown == "false" => "No".into(),
            FieldKind::Enum | FieldKind::Ref => {
                let choice = self.choices[column].iter().find(|(v, _)| *v == shown);
                choice.map_or(shown, |(_, text)| text.clone())
            }
            _ => shown,
        }
    }

    /// The rows as the window draws them. `errors` are by record and field.
    pub fn shown(&self, errors: &BTreeMap<(Uuid, Uuid), String>) -> Vec<GridRow> {
        (0..self.rows.len())
            .filter_map(|row| {
                let (record, stored) = (self.record(row)?, &self.rows[row].record.as_ref()?.0);
                let cell = |(column, field): (usize, &FieldDef)| GridCell {
                    text: self.text(row, column),
                    changed: record.values.get(&field.id) != stored.values.get(&field.id),
                    error: errors
                        .get(&(record.id, field.id))
                        .cloned()
                        .unwrap_or_default(),
                };
                Some(GridRow {
                    key: record.key.clone(),
                    cells: self.fields.iter().enumerate().map(cell).collect(),
                })
            })
            .collect()
    }

    /// Puts a text in every cell of a block, or a pasted table with its first cell in the block's first cell. A table that fits
    /// in the block a whole number of times fills it. Nothing changes when something in it doesn't fit.
    pub fn put(
        &mut self,
        (row, column): (usize, usize),
        (rows, columns): (usize, usize),
        text: &str,
        pasted: bool,
    ) -> Result<(), String> {
        let table = if pasted {
            table_of(text)
        } else {
            vec![vec![text.to_string()]]
        };
        let (high, wide) = (table.len(), table.iter().map(Vec::len).max().unwrap_or(0));
        if high == 0 || wide == 0 {
            return Ok(());
        }
        let fill = |block: usize, table: usize| {
            if block.is_multiple_of(table) {
                block
            } else {
                table
            }
        };
        let (rows, columns) = (fill(rows.max(1), high), fill(columns.max(1), wide));
        for (what, wanted, room) in [
            ("rows", rows, self.rows.len().saturating_sub(row)),
            ("columns", columns, self.fields.len().saturating_sub(column)),
        ] {
            if wanted > room {
                return Err(format!(
                    "Nothing was pasted: it has {wanted} {what}, and there are only {room} from this cell on"
                ));
            }
        }
        let (mut typed, mut wrong) = (Vec::new(), Vec::new());
        for r in 0..rows {
            for (c, word) in (0..columns).filter_map(|c| Some((c, table[r % high].get(c % wide)?)))
            {
                match self.typed(row + r, column + c, word) {
                    Ok(Some(value)) => typed.push((row + r, column + c, value)),
                    Ok(None) => {}
                    Err(why) => wrong.push(format!(
                        "{}, {}: {why}",
                        self.rows[row + r].key,
                        self.fields[column + c].label
                    )),
                }
            }
        }
        if !wrong.is_empty() {
            return Err(format!("Nothing was changed. {}", few(wrong)));
        }
        let mut before: BTreeMap<usize, Values> = BTreeMap::new();
        for (row, column, value) in typed {
            let field = self.fields[column].clone();
            let form = &mut self.rows[row];
            before.entry(row).or_insert_with(|| form.values.clone());
            let at = RowAt {
                path: vec![Step::Field(field.id)],
                field,
                kind: RowKind::Value,
            };
            form.set(&at, &value);
        }
        before.retain(|row, values| self.rows[*row].values != *values);
        if !before.is_empty() {
            self.undo.push(before.into_iter().collect());
        }
        Ok(())
    }

    pub fn undo(&mut self) {
        for (row, values) in self.undo.pop().into_iter().flatten() {
            self.rows[row].values = values;
        }
    }

    /// The block as a spreadsheet takes it.
    pub fn copy(&self, (row, column): (usize, usize), (rows, columns): (usize, usize)) -> String {
        let rows = row..(row + rows).min(self.rows.len());
        let columns = column..(column + columns).min(self.fields.len());
        let quoted = |text: String| {
            if text.contains(['\t', '\n', '\r', '"']) {
                format!("\"{}\"", text.replace('"', "\"\""))
            } else {
                text
            }
        };
        let line = |row| {
            let cells: Vec<String> = columns.clone().map(|c| quoted(self.text(row, c))).collect();
            cells.join("\t")
        };
        rows.map(line).collect::<Vec<_>>().join("\n")
    }

    /// What someone typed in a cell, as the form takes it. None when the cell stays as it is.
    fn typed(&self, row: usize, column: usize, typed: &str) -> Result<Option<String>, String> {
        let (form, field, word) = (&self.rows[row], &self.fields[column], typed.trim());
        if form.hidden.contains(&field.id) {
            return match word {
                "" => Ok(None),
                _ => Err("you don't have a role that sees it".into()),
            };
        }
        if word.is_empty() {
            return Ok(Some(String::new()));
        }
        match field.kind {
            _ if field.is_number() => {
                let word = match field.kind {
                    FieldKind::Percent => word.trim_end_matches('%'),
                    _ => word,
                };
                let old = form.values.get(&field.id).or(field.default.as_ref());
                let old = old.and_then(Value::as_i64);
                let number = match (word.chars().next(), old) {
                    // There is nothing to change in an empty cell.
                    (Some('*' | '/' | '+'), None) => return Ok(None),
                    (Some(sign @ ('*' | '/' | '+')), Some(old)) => {
                        reckon(field, old, sign, &word[1..])
                    }
                    _ => number_typed(field, word),
                };
                match number {
                    Some(number) => Ok(Some(number_digits(field, number))),
                    None => Err(format!("“{word}” isn't a number that fits here")),
                }
            }
            FieldKind::Boolean => match word.to_lowercase().as_str() {
                "yes" | "true" | "1" => Ok(Some("true".into())),
                "no" | "false" | "0" => Ok(Some("false".into())),
                _ => Err(format!("“{word}” isn't Yes or No")),
            },
            FieldKind::Enum | FieldKind::Ref => {
                let choice = self.choices[column]
                    .iter()
                    .find(|(_, t)| same_words(t, word));
                match choice {
                    Some((value, _)) => Ok(Some(value.clone())),
                    None => Err(format!("“{word}” isn't one of its choices")),
                }
            }
            _ => Ok(Some(typed.to_string())),
        }
    }
}

fn same_words(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// A stored number after `*1.1`, `/2` or `+5`, rounded to what the field can hold. None when it can't be worked out.
fn reckon(field: &FieldDef, old: i64, sign: char, by: &str) -> Option<i64> {
    let by = by.trim();
    if sign == '+' {
        return old.checked_add(number_typed(field, by)?);
    }
    let (whole, part) = by.split_once('.').unwrap_or((by, ""));
    let digits = format!("{whole}{part}");
    if digits.is_empty() || digits.len() > 15 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (by, unit) = (digits.parse::<i128>().ok()?, 10_i128.pow(part.len() as u32));
    let (top, bottom) = match sign {
        '*' => (i128::from(old) * by, unit),
        _ => (i128::from(old) * unit, by),
    };
    if bottom == 0 {
        return None;
    }
    let rounded = (top.abs() * 2 + bottom) / (bottom * 2) * top.signum();
    i64::try_from(rounded).ok()
}

/// The cells of a table copied from a spreadsheet: tabs between cells, a line for each row, and quotes around a cell that has
/// either in it.
fn table_of(text: &str) -> Vec<Vec<String>> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let (mut rows, mut cell) = (vec![Vec::new()], String::new());
    let mut quoted = false;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if quoted && letters.peek() == Some(&'"') => {
                letters.next();
                cell.push('"');
            }
            '"' if quoted => quoted = false,
            _ if quoted => cell.push(letter),
            '"' if cell.is_empty() && text.contains(['\t', '\n']) => quoted = true,
            '\t' | '\n' => {
                if let Some(row) = rows.last_mut() {
                    row.push(std::mem::take(&mut cell));
                }
                if letter == '\n' {
                    rows.push(Vec::new());
                }
            }
            _ => cell.push(letter),
        }
    }
    if let Some(row) = rows.last_mut() {
        row.push(cell);
    }
    rows
}

/// Collects the rows of a form.
struct Drawing<'f, 'a> {
    form: &'f Form,
    release: &'a Release,
    english: bool,
    rows: Vec<Row<'a>>,
}

impl<'a> Drawing<'_, 'a> {
    fn push(&mut self, path: &Path, field: &'a FieldDef, kind: RowKind, shown: GameField) {
        self.rows.push(Row {
            path: path.clone(),
            field,
            kind,
            shown,
        });
    }

    /// Everything a field holds.
    fn field(&mut self, field: &'a FieldDef, path: Path, depth: usize) {
        if !self.english && !has_text(&self.release.types, field, &mut Vec::new()) {
            return;
        }
        let value = get(&self.form.values, &path).cloned();
        let help = |row: &mut GameField| {
            row.required = field.required && self.english;
            row.help.clone_from(&field.help);
        };
        let Some(repeat) = field.repeat else {
            let mut row = GameField::new(label_of(field), Control::Line, depth);
            help(&mut row);
            return self.one(field, path, row, depth);
        };
        if field.is_number() {
            let mut row = GameField::new(label_of(field), Control::Lines, depth);
            help(&mut row);
            let lines: Vec<String> = value
                .as_ref()
                .map_or(&[][..], elements)
                .iter()
                .map(|row| match repeat {
                    Repeat::Table => shown(field, Some(row), SOURCE_LANGUAGE),
                    _ => shown(field, Some(&row["value"]), SOURCE_LANGUAGE),
                })
                .collect();
            row.value = lines.join("\n");
            let how = match field.levels {
                Some(l) => format!("One number per line, for levels {} to {}.", l.from, l.to),
                None => "One number per line.".to_string(),
            };
            row.help = format!("{} {how}", row.help).trim_start().to_string();
            return self.push(&path, field, RowKind::Numbers, row);
        }
        let mut heading = GameField::new(label_of(field), Control::Group, depth);
        help(&mut heading);
        let rows = value.as_ref().map_or(&[][..], elements);
        if repeat == Repeat::Table {
            heading.actions.add = self.english && rows.is_empty();
            heading.actions.remove = self.english && !rows.is_empty() && !field.required;
            self.push(&path, field, RowKind::Heading, heading);
            let from = field.levels.map_or(0, |l| l.from as usize);
            for n in 0..rows.len() {
                let mut path = path.clone();
                path.push(Step::Row(n));
                let row = GameField::new(format!("Level {}", from + n), Control::Line, depth + 1);
                self.one(field, path, row, depth + 1);
            }
            return;
        }
        let room = field
            .max_items
            .is_none_or(|most| rows.len() < most as usize);
        heading.actions.add = self.english && room;
        if !rows.is_empty() {
            heading.label = format!("{}: {}", heading.label, rows.len());
        }
        self.push(&path, field, RowKind::Heading, heading);
        for (n, item) in rows.iter().enumerate() {
            let Some(id) = id_of(item) else { continue };
            let mut path = path.clone();
            path.push(Step::Item(id));
            // What players' progress may name can be retired, but not removed.
            let kept =
                repeat == Repeat::KeptList && self.form.live && self.form.opened(&path).is_some();
            let actions = Actions {
                add: false,
                remove: self.english && !kept,
                up: self.english && n > 0,
                down: self.english && n + 1 < rows.len(),
                retire: self.english && repeat == Repeat::KeptList,
                mark: self.english && field.is_shape(),
                roles: false,
            };
            if !field.is_shape() {
                let mut row = GameField::new(format!("{}.", n + 1), Control::Line, depth + 1);
                row.actions = actions;
                self.one(field, path, row, depth + 1);
                continue;
            }
            let open = self.form.unfolded.contains(&path);
            let summary = self.summary(field, &item["value"]);
            let mut row =
                GameField::new(format!("{}. {summary}", n + 1), Control::Group, depth + 1);
            row.open = Some(open);
            row.actions = actions;
            row.retired = item.get("retired").is_some();
            let (mark, roles) = (item_mark(item), item_roles(item));
            self.form.show_access(&mut row, &path, mark, &roles);
            self.push(&path, field, RowKind::Item, row);
            if open {
                self.inside(field, path, depth + 2);
            }
        }
    }

    /// An item in a few words.
    fn summary(&self, field: &FieldDef, value: &Value) -> String {
        let mut single = field.clone();
        single.repeat = None;
        let text = match value.as_object() {
            Some(empty) if empty.is_empty() => String::new(),
            _ => self.release.shown(&single, value).replace('\n', ", "),
        };
        if text.is_empty() {
            return "New".to_string();
        }
        let mut short: String = text.chars().take(SUMMARY).collect();
        if short.len() < text.len() {
            short.push('…');
        }
        short
    }

    /// One value: a row, or the rows of a part under its heading.
    fn one(&mut self, field: &'a FieldDef, path: Path, mut row: GameField, depth: usize) {
        let value = get(&self.form.values, &path);
        match field.kind {
            FieldKind::Struct => {
                let there = value.is_some();
                row.control = Control::Group;
                row.actions.add = self.english && !there && !row.required;
                row.actions.remove |= self.english
                    && there
                    && !row.required
                    && matches!(path.last(), Some(Step::Field(_)));
                let shows = there || row.required;
                self.push(&path, field, RowKind::Heading, row);
                if shows {
                    self.inside(field, path, depth + 1);
                }
            }
            FieldKind::Variant => {
                if self.english {
                    self.case(field, &path, row);
                } else {
                    row.control = Control::Group;
                    self.push(&path, field, RowKind::Heading, row);
                }
                self.cases_fields(field, path, depth + 1);
            }
            FieldKind::Blocks => {
                row.control = Control::Page;
                row.value = match value.map_or(0, |v| elements(v).len()) {
                    0 => "No text yet".into(),
                    1 => "1 block".into(),
                    n => format!("{n} blocks"),
                };
                self.push(&path, field, RowKind::Value, row);
            }
            _ => {
                row.value = shown(field, value, &self.form.language);
                row.control = match field.kind {
                    FieldKind::Boolean => Control::Switch,
                    FieldKind::Colour => Control::Colour,
                    FieldKind::Enum | FieldKind::Ref | FieldKind::Item => Control::Choice,
                    FieldKind::Image => Control::Image,
                    FieldKind::RichText => Control::Lines,
                    FieldKind::Text if field.max_length.is_none_or(|n| n > LONG_TEXT) => {
                        Control::Lines
                    }
                    _ => Control::Line,
                };
                if !self.english {
                    row.help = format!("English: {}", shown(field, value, SOURCE_LANGUAGE));
                } else if field.kind == FieldKind::Formula {
                    row.control = Control::Lines;
                } else if field.kind == FieldKind::DateTime {
                    row.help = format!("{} In UTC, such as 2026-12-24T10:00:00Z.", row.help)
                        .trim_start()
                        .to_string();
                }
                if !field.tokens.is_empty() && self.english {
                    let names: Vec<String> = field
                        .tokens
                        .iter()
                        .map(|t| format!("{{{}}}", t.name))
                        .collect();
                    row.help = format!("{} The game fills in {}.", row.help, names.join(", "))
                        .trim_start()
                        .to_string();
                }
                row.check = field.translated
                    && value
                        .and_then(Text::from_value)
                        .is_some_and(|t| t.check.contains(&self.form.language));
                row.options = self.options(field, row.required);
                self.push(&path, field, RowKind::Value, row);
            }
        }
    }

    /// The rows inside a part whose heading is drawn.
    fn inside(&mut self, field: &'a FieldDef, path: Path, depth: usize) {
        if field.kind == FieldKind::Variant {
            if self.english {
                let label = field.shape_in(&self.release.types).map(|s| s.label.clone());
                let mut row = GameField::new(label.unwrap_or_default(), Control::Choice, depth);
                row.required = true;
                self.case(field, &path, row);
            }
            return self.cases_fields(field, path, depth);
        }
        let shape = field.shape_in(&self.release.types);
        for member in shape.map_or(&[][..], |s| &s.fields) {
            let mut path = path.clone();
            path.push(Step::Field(member.id));
            self.field(member, path, depth);
        }
    }

    fn case(&mut self, field: &'a FieldDef, path: &Path, mut row: GameField) {
        row.control = Control::Choice;
        let value = get(&self.form.values, path);
        row.value = value
            .and_then(|v| v["case"].as_str())
            .unwrap_or_default()
            .to_string();
        if let Some(case) = value.and_then(|v| case_of(&self.release.types, field, v))
            && !case.help.is_empty()
        {
            row.help.clone_from(&case.help);
        }
        let cases = field.shape_in(&self.release.types).map(|s| &s.cases);
        row.options = cases
            .into_iter()
            .flatten()
            .map(|c| (c.id.to_string(), c.label.clone()))
            .collect();
        if !row.required {
            row.options.insert(0, (String::new(), "None".to_string()));
        }
        self.push(path, field, RowKind::Case, row);
    }

    fn cases_fields(&mut self, field: &'a FieldDef, path: Path, depth: usize) {
        let value = get(&self.form.values, &path);
        let case = value.and_then(|v| case_of(&self.release.types, field, v));
        for member in case.map_or(&[][..], |c| &c.fields) {
            let mut path = path.clone();
            path.push(Step::Field(member.id));
            self.field(member, path, depth);
        }
    }

    /// The choices of a field, as (value, label).
    fn options(&self, field: &FieldDef, required: bool) -> Vec<(String, String)> {
        let mut options: Vec<(String, String)> = match field.kind {
            FieldKind::Enum => field
                .options
                .iter()
                .map(|o| (o.id.to_string(), o.label.clone()))
                .collect(),
            FieldKind::Ref => self.sorted(
                self.release
                    .allowed_targets(field)
                    .map(|r| (r.id.to_string(), self.release.name_of(r)))
                    .collect(),
            ),
            // An item of this record, by what is on screen now.
            FieldKind::Item if field.to.is_empty() => {
                self.items_in(field, self.form.type_id, &self.form.values)
            }
            FieldKind::Item => {
                let mut found = Vec::new();
                for record in self.release.allowed_targets(field) {
                    let name = self.release.name_of(record);
                    for (id, label) in self.items_in(field, record.type_id, &record.values) {
                        found.push((format!("{} {id}", record.id), format!("{name}: {label}")));
                    }
                }
                found
            }
            _ => return Vec::new(),
        };
        if !required {
            options.insert(0, (String::new(), "None".to_string()));
        }
        options
    }

    fn sorted(&self, mut options: Vec<(String, String)>) -> Vec<(String, String)> {
        options.sort_by_key(|(_, name)| name.to_lowercase());
        options
    }

    /// The items a link can point to in the values of one record, as (id, label).
    fn items_in(&self, field: &FieldDef, type_id: Uuid, values: &Values) -> Vec<(String, String)> {
        let list = field.items_of.as_ref().and_then(|name| {
            let ty = self.release.type_by_id(type_id)?;
            ty.field(name)
        });
        let Some(list) = list else {
            return Vec::new();
        };
        values
            .get(&list.id)
            .map_or(&[][..], elements)
            .iter()
            .enumerate()
            .filter_map(|(n, item)| {
                let label = format!("{}. {}", n + 1, self.summary(list, &item["value"]));
                Some((id_of(item)?.to_string(), label))
            })
            .collect()
    }
}
