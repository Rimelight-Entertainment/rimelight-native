//! Game content (`/p/:key/content`): the records of each type, such as items and currencies, and the form that edits a
//! record's draft. The types come from the server, so the form has no field of its own: it draws whatever the type file says.
//! The same Rust checks run here, in `gtc` and before a release.
//!
//! The form itself is in [`crate::game_form`]. An image is uploaded as soon as it is chosen, and the draft holds its hash.

use crate::game_form::{
    Action, Form, GameField, Grid, GridColumn, GridRow, LANGUAGES, PLACES, RoleChoice, RowAt, few,
};
use crate::game_releases::{day_text, shown};
use crate::routes::game_page_route;
use game_content::{
    Class, Curve, FieldDef, FieldKind, Mark, Need, Record, Release, Repeat, SOURCE_LANGUAGE,
    Severity, TypeDef, change, check, number_digits,
};
use serde_json::Value;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use space_client::error::ClientError;
use space_client::game_content::{GameRecord, GameVersion};
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource, decode_picture, error_text};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Who may see a record, as (value, label).
pub const MARKS: [(&str, &str); 3] = [
    ("", "Everyone"),
    ("not_listed", "Everyone, but not listed"),
    ("internal", "Staff only"),
];

pub(crate) fn mark_value(mark: Option<Mark>) -> &'static str {
    match mark {
        None => "",
        Some(Mark::NotListed) => "not_listed",
        Some(Mark::Internal) => "internal",
    }
}

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct GameRow {
    pub id: String,
    pub name: String,
    pub key: String,
    pub code: String,
    pub status: String,
    pub updated_by: String,
}

/// The most records named under "Used by".
const USES: usize = 20;

/// What the table lists.
#[derive(Debug, Clone, Default, PartialEq)]
enum Listing {
    #[default]
    Nothing,
    Type(Uuid),
    /// Every draft, of any type.
    Drafts,
    /// The records with texts to translate into a language, or to check.
    Translate(String),
    /// The types themselves.
    Types,
    /// The fields of a type.
    Fields(Uuid),
}

impl Listing {
    /// How the window names it.
    fn value(&self) -> String {
        match self {
            Self::Nothing => String::new(),
            Self::Type(id) => id.to_string(),
            Self::Drafts => "drafts".into(),
            Self::Translate(language) => format!("translate {language}"),
            Self::Types => "types".into(),
            Self::Fields(id) => format!("fields {id}"),
        }
    }

    fn from_value(value: &str) -> Self {
        let id = |text| Uuid::parse_str(text).ok();
        match value.split_once(' ') {
            Some(("translate", language)) => Self::Translate(language.into()),
            Some(("fields", ty)) => id(ty).map_or(Self::Nothing, Self::Fields),
            _ if value == "drafts" => Self::Drafts,
            _ if value == "types" => Self::Types,
            _ => id(value).map_or(Self::Nothing, Self::Type),
        }
    }

    /// The table's column headers.
    fn headers(&self) -> [&'static str; 5] {
        match self {
            Self::Types => ["Type", "Code name", "Player codes", "Holds", "Status"],
            Self::Fields(_) => ["Field", "Code name", "Needed by", "Holds", "Group"],
            _ => ["Name", "Key", "Code", "Status", "Changed by"],
        }
    }
}

/// Everything the page knows: what a release would hold if every draft were in it.
#[derive(Default)]
struct Shared {
    generation: u64,
    release: Release,
    /// The server's rows, by record id.
    rows: BTreeMap<Uuid, GameRecord>,
    can_edit: bool,
    /// The roles that content can be limited to.
    roles: Vec<String>,
    listing: Listing,
    /// What the list is searched for, in lowercase. A search covers every type.
    find: String,
    form: Option<Form>,
    /// Every record of the type at once, while someone edits them that way.
    grid: Option<Grid>,
    /// The grid as the window has it.
    grid_rows: Vec<GridRow>,
    saving: bool,
    /// The images seen so far, by hash.
    pictures: HashMap<String, SharedPixelBuffer<Rgba8Pixel>>,
}

impl Shared {
    /// The type on screen, when the table lists one.
    fn ty(&self) -> Option<&TypeDef> {
        match self.listing {
            Listing::Type(id) => self.release.type_by_id(id),
            _ => None,
        }
    }

    fn table(&self) -> Vec<GameRow> {
        match self.listing {
            _ if !self.find.is_empty() => {}
            Listing::Types => return self.release.types.iter().map(type_row).collect(),
            Listing::Fields(id) => {
                return self
                    .release
                    .type_by_id(id)
                    .map(field_rows)
                    .unwrap_or_default();
            }
            _ => {}
        }
        let problems = match self.listing {
            Listing::Drafts => self.problem_counts(),
            _ => BTreeMap::new(),
        };
        let mut rows: Vec<GameRow> = self
            .release
            .records
            .values()
            .filter_map(|record| {
                let row = self.rows.get(&record.id)?;
                let ty = self.release.type_by_id(record.type_id)?;
                let status = match &self.listing {
                    _ if !self.find.is_empty() => {
                        self.matches(record).then(|| status(ty, record, row).into())
                    }
                    Listing::Nothing | Listing::Types | Listing::Fields(_) => return None,
                    Listing::Type(id) => (ty.id == *id).then(|| status(ty, record, row).into()),
                    Listing::Drafts => (row.draft && !ty.preview)
                        .then(|| self.draft_status(record, row, problems.get(&record.id))),
                    Listing::Translate(_) if ty.preview => None,
                    Listing::Translate(language) => {
                        match self.release.to_translate(record, language) {
                            (0, 0) => None,
                            (0, check) => Some(format!("{check} to check")),
                            (missing, 0) => Some(format!("{missing} to translate")),
                            (missing, check) => {
                                Some(format!("{missing} to translate, {check} to check"))
                            }
                        }
                    }
                }?;
                Some(GameRow {
                    id: record.id.to_string(),
                    name: self.release.name_of(record),
                    key: record.key.clone(),
                    code: record.code.map(|c| format!("#{c}")).unwrap_or_default(),
                    status,
                    updated_by: row.updated_by.clone().unwrap_or_default(),
                })
            })
            .collect();
        rows.sort_by(|a, b| a.key.cmp(&b.key));
        rows
    }

    /// Whether a record's name, key, player code or texts have what is searched for. Only what the person may see is here.
    fn matches(&self, record: &Record) -> bool {
        fn any_text(value: &Value, find: &str) -> bool {
            match value {
                // Ids and hashes of images aren't words.
                Value::String(text) => {
                    Uuid::parse_str(text).is_err()
                        && text.len() != 64
                        && text.to_lowercase().contains(find)
                }
                Value::Array(items) => items.iter().any(|v| any_text(v, find)),
                Value::Object(parts) => parts.values().any(|v| any_text(v, find)),
                _ => false,
            }
        }
        record.key.contains(&self.find)
            || record.code.is_some_and(|c| format!("#{c}") == self.find)
            || self
                .release
                .name_of(record)
                .to_lowercase()
                .contains(&self.find)
            || record.values.values().any(|v| any_text(v, &self.find))
    }

    /// How many errors each record has.
    fn problem_counts(&self) -> BTreeMap<Uuid, usize> {
        let mut out = BTreeMap::new();
        for problem in check(&self.release, None) {
            if let (Severity::Error, Some(id)) = (problem.severity, problem.subject) {
                *out.entry(id).or_default() += 1;
            }
        }
        out
    }

    /// Whether a draft can be released, and what is in its way.
    fn draft_status(&self, record: &Record, row: &GameRecord, problems: Option<&usize>) -> String {
        // What it points to must be live, or ready to go live with it.
        let waits_for: Vec<String> = self
            .release
            .points_to(record)
            .into_iter()
            .filter(|id| self.rows.get(id).is_some_and(|r| !r.live && !r.ready))
            .filter_map(|id| Some(self.release.name_of(self.release.records.get(&id)?)))
            .collect();
        match problems {
            _ if row.moved => "Live changed".into(),
            Some(1) => "1 problem".into(),
            Some(n) => format!("{n} problems"),
            None if !waits_for.is_empty() => format!("Waits for {}", waits_for.join(", ")),
            None if row.ready => "Ready".into(),
            None => "Draft".into(),
        }
    }

    /// What the table can list, as (value, label).
    fn listings(&self) -> Vec<(String, String)> {
        let types = self.release.types.iter().filter(|t| !t.is_shape());
        let mut out: Vec<(String, String)> = types
            .map(|t| (Listing::Type(t.id).value(), t.plural.clone()))
            .collect();
        if out.is_empty() {
            return out;
        }
        out.push((Listing::Drafts.value(), "All drafts".into()));
        for (language, name) in LANGUAGES.iter().filter(|(l, _)| *l != SOURCE_LANGUAGE) {
            let listing = Listing::Translate((*language).into());
            out.push((listing.value(), format!("To translate: {name}")));
        }
        out.push((Listing::Types.value(), "Types".into()));
        if let Listing::Fields(id) = self.listing
            && let Some(ty) = self.release.type_by_id(id)
        {
            out.push((self.listing.value(), format!("Fields of {}", ty.label)));
        }
        out
    }

    /// The type a row of the type lists leads to: the type itself, or the one that describes a field's parts.
    fn type_behind(&self, row: Uuid) -> Option<Uuid> {
        let types = &self.release.types;
        let mut fields = types.iter().flat_map(TypeDef::all_fields);
        self.release
            .type_by_id(row)
            .or_else(|| fields.find(|f| f.id == row)?.shape_in(types))
            .map(|t| t.id)
    }

    /// The versions in which a record changed and what changed in each, newest first. Names are the ones used now.
    fn history(&self, id: Uuid, versions: &[GameVersion]) -> String {
        let mut before = self.release.clone();
        before.records.remove(&id);
        let mut out = Vec::new();
        for version in versions.iter().rev() {
            let Ok(record) = serde_json::from_str::<Record>(&version.body) else {
                continue;
            };
            let mut after = before.clone();
            after.records.insert(id, record);
            let mut text = day_text(&version.live_at);
            if !version.version.is_empty() {
                text = format!("{}, {text}", version.version);
            }
            if let Some(name) = &version.made_by {
                text.push_str(&format!(", {name}"));
            }
            if out.is_empty() {
                text.push_str("\nFirst version");
            } else if let Some(change) = change(&before, &after, id) {
                text.push_str(&format!("\n{}", shown(change, true).details));
            }
            out.push(text);
            before = after;
        }
        out.reverse();
        out.join("\n\n")
    }

    /// The form's record as it would be saved, and what is wrong with it. A new record has no id or code yet, so it borrows
    /// ones that can't clash.
    fn problems(&self) -> (BTreeMap<Uuid, String>, Vec<String>) {
        let (mut fields, mut others) = (BTreeMap::new(), Vec::new());
        let Some((form, ty)) = self
            .form
            .as_ref()
            .and_then(|f| Some((f, self.release.type_by_id(f.type_id)?)))
        else {
            return (fields, others);
        };
        let base = form
            .record
            .as_ref()
            .map_or_else(|| blank(ty), |(record, _)| record.clone());
        let is_new = form.record.is_none();
        let record = form.filled(base);
        let id = record.id;
        let mut release = self.release.clone();
        release.records.insert(id, record);
        let found = check(&release, None)
            .into_iter()
            .filter(|p| p.subject == Some(id) && p.severity == Severity::Error);
        for problem in found {
            // The field or the key is already named on screen.
            let text = problem
                .text
                .split_once(": ")
                .map_or(problem.text.as_str(), |(_, rest)| rest)
                .to_string();
            match problem.field.and_then(|f| ty.field_by_id(f)) {
                Some(field) => {
                    fields.entry(field.id).or_insert(text);
                }
                None if is_new && text == "it has no player code" => {}
                None => others.push(text),
            }
        }
        (fields, others)
    }

    /// What the form would break in other records that are live or ready, when it is released: retiring something that
    /// another person's ready draft uses, for example.
    fn breaks(&self) -> Vec<String> {
        let form = self.form.as_ref();
        let stored = form.and_then(|f| Some((f, &f.record.as_ref()?.0)));
        stored.map_or_else(Vec::new, |(form, base)| {
            self.broken_by(&[form.filled(base.clone())])
        })
    }

    /// What changes to some records would break in others that are live or ready.
    fn broken_by(&self, changed: &[Record]) -> Vec<String> {
        let errors = |release: &Release| -> BTreeMap<(Uuid, String), Uuid> {
            check(release, None)
                .into_iter()
                .filter(|p| p.severity == Severity::Error)
                .filter_map(|p| {
                    let id = p.subject.filter(|id| changed.iter().all(|r| r.id != *id))?;
                    Some(((id, p.text), id))
                })
                .collect()
        };
        let before = errors(&self.release);
        let mut release = self.release.clone();
        let changed = changed.iter().map(|r| (r.id, r.clone()));
        release.records.extend(changed);
        errors(&release)
            .into_iter()
            .filter(|(problem, _)| !before.contains_key(problem))
            .filter(|(_, id)| self.rows.get(id).is_some_and(|r| r.ready || !r.draft))
            .map(|((_, text), _)| text)
            .collect()
    }

    /// What is wrong in the grid, by record and field, and what is wrong with a changed record as a whole.
    fn grid_problems(&self) -> (BTreeMap<(Uuid, Uuid), String>, Vec<String>) {
        let (mut cells, mut changed) = (BTreeMap::new(), Vec::new());
        let Some(grid) = &self.grid else {
            return (cells, changed);
        };
        let records = grid.records();
        let mut release = self.release.clone();
        release
            .records
            .extend(records.iter().map(|r| (r.id, r.clone())));
        for problem in check(&release, None) {
            let Some(id) = problem
                .subject
                .filter(|_| problem.severity == Severity::Error)
            else {
                continue;
            };
            if let Some(field) = problem.field {
                let text = problem.text.split_once(": ").map_or("", |(_, rest)| rest);
                cells.entry((id, field)).or_insert_with(|| text.to_string());
            }
            if records.iter().any(|r| r.id == id) {
                changed.push(problem.text);
            }
        }
        (cells, changed)
    }

    /// Why the records changed in the grid can't be marked ready. None when they can, or aren't.
    fn grid_not_ready(&self) -> Option<String> {
        let grid = self.grid.as_ref().filter(|g| g.ready)?;
        let (_, mut problems) = self.grid_problems();
        problems.extend(self.broken_by(&grid.records()));
        (!problems.is_empty())
            .then(|| format!("Fix these before marking them ready: {}", few(problems)))
    }

    /// The form's record with what is typed, and the release with it in it.
    fn typed_record(&self) -> Option<(Record, Release)> {
        let form = self.form.as_ref()?;
        let ty = self.release.type_by_id(form.type_id)?;
        let base = form.record.as_ref();
        let record = form.filled(base.map_or_else(|| blank(ty), |(record, _)| record.clone()));
        let mut release = self.release.clone();
        release.records.insert(record.id, record.clone());
        Some((record, release))
    }

    /// The inputs of the formula in the form with what is typed for them, and what comes out. Nothing unless it is being tried.
    fn trial(&self) -> (Vec<PreviewLine>, Vec<PreviewLine>) {
        let line = |style, label: String, text: String| PreviewLine { style, label, text };
        let form = self.form.as_ref().filter(|f| f.place == "try");
        let Some((form, (record, release))) = form.zip(self.typed_record()) else {
            return Default::default();
        };
        let ready = match release.formula(&record) {
            Some(Ok(ready)) => ready,
            Some(Err(text)) => {
                let text = format!("The formula {text}.");
                return (Vec::new(), vec![line("note", String::new(), text)]);
            }
            None => return Default::default(),
        };
        let typed = |n: usize| form.trial.get(n).map_or("", |t| t.trim());
        let inputs = ready.inputs.iter().enumerate();
        let inputs = inputs
            .map(|(n, name)| line("input", name.clone(), typed(n).to_string()))
            .collect();
        let numbers: Result<Vec<f64>, &str> = (0..ready.inputs.len())
            .map(|n| match typed(n) {
                "" => Ok(0.0),
                text => text
                    .parse()
                    .ok()
                    .filter(|n: &f64| n.is_finite())
                    .ok_or(text),
            })
            .collect();
        let nothing = "nothing, so the game uses 0";
        let result = match numbers {
            Ok(numbers) => ready.result(&numbers).unwrap_or_else(|| nothing.into()),
            Err(text) => format!("\"{text}\" isn't a number"),
        };
        let mut out = vec![line("title", String::new(), result)];
        if !ready.cases.is_empty() {
            out.push(line("section", String::new(), "Cases".into()));
        }
        let shown = |n: Option<i64>| n.map_or(nothing.to_string(), |n| ready.shown(n));
        out.extend(ready.cases.iter().enumerate().map(|(n, case)| {
            let found = shown(case.found);
            let text = match case.passes() {
                true => format!("Right: {found}"),
                false => format!(
                    "Wrong: gives {found}, and should give {}",
                    shown(case.expected)
                ),
            };
            line("fact", format!("Case {}", n + 1), text)
        }));
        (inputs, out)
    }

    /// The curve in the form, while its chart is shown.
    fn chart(&self) -> Option<Curve> {
        self.form.as_ref().filter(|f| f.place == "chart")?;
        let (record, release) = self.typed_record()?;
        release.curve(&record)
    }

    /// The form's record as players see it, and the hash of its picture. Nothing while it is being edited.
    fn preview(&self) -> (Vec<PreviewLine>, Option<String>) {
        let line = |style, label: &str, text: &str| PreviewLine {
            style,
            label: label.into(),
            text: text.into(),
        };
        let place = self.form.as_ref().map_or("", |f| f.place);
        if place == "try" {
            return (self.trial().1, None);
        }
        if place == "chart" {
            let problems = self.typed_record().map(|(record, release)| {
                let of = release.calculation_problems(&record);
                of.iter().map(|text| line("note", "", text)).collect()
            });
            return (problems.unwrap_or_default(), None);
        }
        let shown = self.form.as_ref().filter(|f| !f.place.is_empty());
        let Some((form, ty)) = shown.and_then(|f| Some((f, self.release.type_by_id(f.type_id)?)))
        else {
            return Default::default();
        };
        // A page can show a value of the record that is being edited.
        let Some((record, release)) = self.typed_record() else {
            return Default::default();
        };
        let game = form.place == "game";
        let why = match record.mark {
            Some(Mark::Internal) => "Players don't see this. It is for staff only.",
            Some(Mark::NotListed) => {
                "Players can meet this in the game, but no list, search or page shows it."
            }
            None if game && ty.class == Class::Page => "Pages are only on the web.",
            None => "",
        };
        let view = release.view(&record, &form.language, game);
        let Some(view) = view.filter(|_| why.is_empty()) else {
            return (vec![line("note", "", why)], None);
        };
        let mut out = vec![line("title", "", &view.name)];
        let gone = if view.retired { ", retired" } else { "" };
        out.push(line("note", "", &format!("{}{gone}", view.kind)));
        out.extend(view.intro.iter().map(|text| line("text", "", text)));
        for (group, facts) in &view.sections {
            if !group.is_empty() {
                out.push(line("section", "", group));
            }
            out.extend(facts.iter().map(|(label, text)| line("fact", label, text)));
        }
        if !view.text.is_empty() {
            out.push(line("section", "", "Page"));
        }
        out.extend(view.text.iter().map(|text| line("text", "", text)));
        (out, view.image)
    }

    /// Why the form can't be marked ready. None when it can, or isn't marked.
    fn not_ready(&self) -> Option<String> {
        self.form.as_ref().filter(|form| form.ready)?;
        let (fields, mut text) = self.problems();
        text.extend(self.breaks());
        if fields.is_empty() && text.is_empty() {
            return None;
        }
        text.push("Fix these before marking it ready".to_string());
        Some(text.join(". "))
    }

    fn view(&self, with_errors: bool) -> Option<GameForm> {
        let form = self.form.as_ref()?;
        let ty = self.release.type_by_id(form.type_id)?;
        let (errors, others) = if with_errors {
            self.problems()
        } else {
            Default::default()
        };
        let rows = form.rows(&self.release, ty, &errors);
        let fields = rows.into_iter().map(|r| r.shown).collect();
        let can_edit = self.can_edit && !ty.preview;
        let row = form.record.as_ref().and_then(|(r, _)| self.rows.get(&r.id));
        Some(GameForm {
            title: match &form.record {
                Some((record, _)) => self.release.name_of(record),
                None => format!("New {}", ty.label.to_lowercase()),
            },
            code: form
                .record
                .as_ref()
                .and_then(|(r, _)| r.code)
                .map(|c| format!("#{c}"))
                .unwrap_or_default(),
            key: form.key.clone(),
            ready: form.ready,
            needs_build: form.needs_build,
            retired: form.retired,
            used_by_code: form.used_by_code,
            mark: mark_value(form.mark),
            roles: match form.mark {
                Some(Mark::Internal) => form.role_choices(&form.roles),
                _ => Vec::new(),
            },
            language: form.language.clone(),
            place: form.place,
            places: places(ty),
            preview: self.preview().0,
            trial: self.trial().0,
            chart: self.chart(),
            discard: match row {
                _ if !form.hidden.is_empty() => "",
                Some(row) if row.draft && can_edit && row.live => "Discard draft",
                Some(row) if row.draft && can_edit => "Delete",
                _ => "",
            },
            note: if ty.preview {
                "This is a copy. It is still made in the game's editor, and can be changed here once its type moves."
            } else if row.is_some_and(|r| r.moved) {
                "The live version changed after this draft was started. Save to keep the draft, or discard it to start \
                 again from live."
            } else if form.hidden.iter().any(|id| ty.field_by_id(*id).is_none()) {
                "Some items in its lists are limited to roles you don't have, so they aren't shown. Saving keeps them."
            } else {
                ""
            },
            can_edit,
            used_by: form
                .record
                .as_ref()
                .map(|(record, _)| self.uses(record.id))
                .unwrap_or_default(),
            fields,
            error: others.join(". "),
        })
    }

    /// The records that point to this one, as a sentence.
    fn uses(&self, id: Uuid) -> String {
        let mut names: Vec<String> = self
            .release
            .used_by(id)
            .into_iter()
            .map(|(record, field)| format!("{} ({field})", self.release.name_of(record)))
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        let more = names.len().saturating_sub(USES);
        names.truncate(USES);
        if more > 0 {
            names.push(format!("{more} more"));
        }
        names.join(", ")
    }

    fn grid_shown(&self) -> Vec<GridRow> {
        let grid = self.grid.as_ref();
        grid.map_or_else(Vec::new, |g| g.shown(&self.grid_problems().0))
    }

    /// The images on screen, as (index, hash).
    fn images(&self) -> Vec<(usize, String)> {
        let form = self.form.as_ref();
        let mut out = form.map_or_else(Vec::new, |form| form.images(&self.release));
        out.extend(self.preview().1.map(|hash| (PREVIEW, hash)));
        out
    }

    /// What the row at `index` edits.
    fn row_at(&self, index: i32) -> Option<RowAt> {
        self.form.as_ref()?.row_at(&self.release, index)
    }
}

pub(crate) fn status(ty: &TypeDef, record: &Record, row: &GameRecord) -> &'static str {
    match row {
        _ if ty.preview => "Preview",
        r if !r.draft && record.retired => "Retired",
        r if !r.draft => "Live",
        r if r.moved => "Live changed",
        r if r.ready => "Ready",
        _ => "Draft",
    }
}

/// An empty record of a type. Its id is the highest there is, so the checks blame it, not a saved record, for a clash.
fn blank(ty: &TypeDef) -> Record {
    Record {
        id: Uuid::max(),
        type_id: ty.id,
        key: String::new(),
        code: None,
        retired: false,
        used_by_code: false,
        mark: None,
        values: BTreeMap::new(),
        marks: BTreeMap::new(),
        roles: Default::default(),
        limits: BTreeMap::new(),
    }
}

/// What the form of a record of this type can show.
fn places(ty: &TypeDef) -> Vec<(&'static str, &'static str)> {
    let all = PLACES.into_iter();
    all.filter(|(place, _)| match *place {
        "try" => ty.class == Class::Formula,
        "chart" => ty.class == Class::Curve,
        _ => true,
    })
    .collect()
}

/// The place of the preview's picture among the pictures of a form.
pub const PREVIEW: usize = usize::MAX;

/// One line of a preview.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewLine {
    /// `title`, `note`, `text`, `section` or `fact`.
    pub style: &'static str,
    /// Of a fact.
    pub label: String,
    pub text: String,
}

/// The form as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct GameForm {
    pub title: String,
    pub code: String,
    pub key: String,
    pub ready: bool,
    pub needs_build: bool,
    pub retired: bool,
    pub used_by_code: bool,
    /// One of [`MARKS`].
    pub mark: &'static str,
    /// The roles it can be limited to. Empty when it isn't staff only.
    pub roles: Vec<RoleChoice>,
    /// One of [`crate::game_form::LANGUAGES`].
    pub language: String,
    /// One of [`PLACES`], and what the record looks like there.
    pub place: &'static str,
    /// The ones this record has.
    pub places: Vec<(&'static str, &'static str)>,
    pub preview: Vec<PreviewLine>,
    /// The inputs of a formula that is being tried.
    pub trial: Vec<PreviewLine>,
    /// The curve whose chart is shown.
    pub chart: Option<Curve>,
    /// The label of the button that discards the draft. Empty when there is none.
    pub discard: &'static str,
    pub note: &'static str,
    pub can_edit: bool,
    /// The records that point to this one. Empty when none do.
    pub used_by: String,
    pub fields: Vec<GameField>,
    /// What is wrong with the record as a whole.
    pub error: String,
}

/// The window side of the page.
pub trait GameWindow: slint::ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_error(&self, text: &str);
    /// What can be listed, as (value, label), and the chosen one.
    fn show_types(&self, types: Vec<(String, String)>, chosen: &str, can_add: bool);
    /// The headers of the table. `wide` gives the fourth column more room.
    fn show_columns(&self, headers: [&str; 5], wide: bool);
    fn show_rows(&self, rows: Vec<GameRow>);
    /// Opens the form, or fills it again. None closes it.
    fn show_form(&self, form: Option<GameForm>);
    /// A field's value changed: updates its row without rebuilding the others, so typing keeps the focus.
    fn show_value(&self, index: usize, value: &str);
    /// Shows the picture of an image field, or of the preview at [`PREVIEW`].
    fn show_picture(&self, index: usize, picture: &SharedPixelBuffer<Rgba8Pixel>);
    /// Shows the versions of the record in the form.
    fn show_history(&self, text: &str);
    fn show_form_error(&self, text: &str);
    fn show_saving(&self, saving: bool);
    fn ask_reload(&self);
    fn on_reload(&self, f: impl Fn() + 'static);
    fn on_select_type(&self, f: impl Fn(String) + 'static);
    fn on_find(&self, f: impl Fn(String) + 'static);
    fn on_new(&self, f: impl Fn() + 'static);
    fn on_edit(&self, f: impl Fn(String) + 'static);
    fn on_cancel(&self, f: impl Fn() + 'static);
    fn on_save(&self, f: impl Fn() + 'static);
    fn on_field_changed(&self, f: impl Fn(i32, String) + 'static);
    fn on_key_changed(&self, f: impl Fn(String) + 'static);
    fn on_ready_changed(&self, f: impl Fn(bool) + 'static);
    fn on_needs_build_changed(&self, f: impl Fn(bool) + 'static);
    fn on_retired_changed(&self, f: impl Fn(bool) + 'static);
    fn on_used_by_code_changed(&self, f: impl Fn(bool) + 'static);
    fn on_mark_changed(&self, f: impl Fn(String) + 'static);
    /// A role was ticked or unticked for a row, or for the whole record at -1.
    fn on_role_toggled(&self, f: impl Fn(i32, String) + 'static);
    fn on_select_language(&self, f: impl Fn(String) + 'static);
    fn on_confirm_text(&self, f: impl Fn(i32) + 'static);
    /// A button of a row, by the row and the name of an [`Action`].
    fn on_row_action(&self, f: impl Fn(i32, String) + 'static);
    fn on_choose_image(&self, f: impl Fn(i32) + 'static);
    fn on_discard(&self, f: impl Fn() + 'static);
    /// The text of the page in the form was asked for.
    fn on_open_page(&self, f: impl Fn() + 'static);
    fn navigate(&self, route: &str);
    /// Edit, or one of the previews.
    fn on_select_place(&self, f: impl Fn(String) + 'static);
    /// Shows other lines in the preview, and leaves the rest of the form alone.
    fn show_preview(&self, lines: Vec<PreviewLine>);
    fn show_chart(&self, curve: &Curve);
    /// A number was typed for an input of a formula that is being tried.
    fn on_trial_changed(&self, f: impl Fn(i32, String) + 'static);
    /// The number at a place of the curve was dragged to another one.
    fn on_chart_put(&self, f: impl Fn(i32, f32) + 'static);
    /// Opens the grid. None closes it.
    fn show_grid(&self, grid: Option<(Vec<GridColumn>, Vec<GridRow>)>);
    fn show_grid_row(&self, index: usize, row: GridRow);
    /// How many records are changed, whether a change can be undone, and what went wrong.
    fn show_grid_state(&self, changed: usize, can_undo: bool, error: &str);
    fn copy_text(&self, text: &str);
    fn on_open_grid(&self, f: impl Fn() + 'static);
    fn on_close_grid(&self, f: impl Fn() + 'static);
    /// A text for the block of cells at (row, column) of (rows, columns), and whether it was pasted.
    fn on_grid_put(&self, f: impl Fn((usize, usize), (usize, usize), String, bool) + 'static);
    fn on_grid_copy(&self, f: impl Fn((usize, usize), (usize, usize)) + 'static);
    fn on_grid_undo(&self, f: impl Fn() + 'static);
    fn on_grid_ready(&self, f: impl Fn(bool) + 'static);
    fn on_grid_save(&self, f: impl Fn() + 'static);
}

/// The game content page. Clones share the state.
pub struct Game<W: GameWindow> {
    ui: slint::Weak<W>,
    data: DataCell,
    /// The key of the project, for the routes of pages.
    project: String,
    shared: Arc<Mutex<Shared>>,
}

impl<W: GameWindow> Clone for Game<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            project: self.project.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the page's callbacks on `ui`. `data` is the session's slot, as the other pages use it.
pub fn wire<W: GameWindow>(ui: &W, data: DataCell, project: String) -> Game<W> {
    let page = Game {
        ui: ui.as_weak(),
        data,
        project,
        shared: Arc::default(),
    };
    let p = page.clone();
    ui.on_reload(move || p.load());
    let p = page.clone();
    ui.on_select_type(move |id| p.select(&id));
    let p = page.clone();
    ui.on_find(move |text| {
        let Some(ui) = p.ui.upgrade() else { return };
        let mut s = lock(&p.shared);
        s.find = text.trim().to_lowercase();
        show_list(&ui, &s);
    });
    let p = page.clone();
    ui.on_new(move || p.open(None));
    let p = page.clone();
    ui.on_edit(move |id| p.open(Uuid::parse_str(&id).ok()));
    let p = page.clone();
    ui.on_cancel(move || p.close());
    let p = page.clone();
    ui.on_save(move || p.save());
    let p = page.clone();
    ui.on_field_changed(move |index, value| p.set_field(index, value));
    let p = page.clone();
    ui.on_key_changed(move |key| p.change(|form| form.key = key));
    let p = page.clone();
    ui.on_ready_changed(move |ready| p.change(|form| form.ready = ready));
    let p = page.clone();
    ui.on_needs_build_changed(move |needed| p.change(|form| form.needs_build = needed));
    let p = page.clone();
    ui.on_retired_changed(move |retired| p.change(|form| form.retired = retired));
    let p = page.clone();
    ui.on_used_by_code_changed(move |used| p.change(|form| form.used_by_code = used));
    let p = page.clone();
    ui.on_mark_changed(move |mark| {
        p.change(|form| {
            form.set_mark(match mark.as_str() {
                "not_listed" => Some(Mark::NotListed),
                "internal" => Some(Mark::Internal),
                _ => None,
            });
        });
        p.show_again();
    });
    let p = page.clone();
    ui.on_role_toggled(move |index, role| {
        if index < 0 {
            p.change(|form| form.toggle_role(None, &role));
        } else {
            p.change_row(index, |form, row| form.toggle_role(Some(row), &role));
        }
        p.show_again();
    });
    let p = page.clone();
    ui.on_select_language(move |language| {
        p.change(|form| form.language = language);
        p.show_again();
    });
    let p = page.clone();
    ui.on_confirm_text(move |index| p.confirm(index));
    let p = page.clone();
    ui.on_row_action(move |index, action| p.act(index, &action));
    let p = page.clone();
    ui.on_discard(move || p.discard());
    let p = page.clone();
    ui.on_choose_image(move |index| p.choose_image(index));
    let p = page.clone();
    ui.on_open_page(move || p.open_page());
    let p = page.clone();
    ui.on_select_place(move |place| {
        let place = PLACES.iter().find(|(value, _)| *value == place);
        p.change(|form| form.place = place.map_or("", |(value, _)| value));
        p.show_again();
    });
    let p = page.clone();
    ui.on_trial_changed(move |index, text| p.try_input(index, text));
    let p = page.clone();
    ui.on_chart_put(move |index, value| p.put_on_chart(index, value));
    let p = page.clone();
    ui.on_open_grid(move || p.open_grid());
    let p = page.clone();
    ui.on_close_grid(move || p.close_grid());
    let p = page.clone();
    ui.on_grid_put(move |at, size, text, pasted| {
        p.change_grid(|grid| grid.put(at, size, &text, pasted));
    });
    let p = page.clone();
    ui.on_grid_copy(move |at, size| {
        let text = lock(&p.shared).grid.as_ref().map(|g| g.copy(at, size));
        if let (Some(ui), Some(text)) = (p.ui.upgrade(), text) {
            ui.copy_text(&text);
        }
    });
    let p = page.clone();
    ui.on_grid_undo(move || {
        p.change_grid(|grid| {
            grid.undo();
            Ok(())
        });
    });
    let p = page.clone();
    ui.on_grid_ready(move |ready| {
        if let Some(grid) = lock(&p.shared).grid.as_mut() {
            grid.ready = ready;
        }
    });
    let p = page.clone();
    ui.on_grid_save(move || p.save_grid());
    page
}

/// Fills `shared` from the server's answer. Records whose contents can't be read are left out of the list.
fn deliver(shared: &mut Shared, types: Vec<TypeDef>, can_edit: bool, records: Vec<GameRecord>) {
    let gone = match shared.listing {
        Listing::Nothing => true,
        Listing::Type(id) | Listing::Fields(id) => !types.iter().any(|t| t.id == id),
        _ => false,
    };
    if gone {
        let first = types.iter().find(|t| t.name == "Item").or(types.first());
        shared.listing = first.map_or(Listing::Nothing, |t| Listing::Type(t.id));
    }
    shared.release = Release {
        types,
        ..Release::default()
    };
    shared.rows.clear();
    shared.can_edit = can_edit;
    for row in records {
        if let Some(record) = row.record() {
            if !row.hidden.is_empty() {
                // The checks then don't miss what is hidden.
                shared.release.filtered.insert(record.id, String::new());
            }
            shared.release.records.insert(record.id, record);
            shared.rows.insert(row.id, row);
        }
    }
}

impl<W: GameWindow> Game<W> {
    fn run<T, F, Fut, D>(&self, work: F, done: D)
    where
        T: Send + 'static,
        F: FnOnce(Arc<space_client::api::ApiClient>, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, ClientError>>,
        D: FnOnce(&W, Result<T, ClientError>) + Send + 'static,
    {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        if let Some(source) = source {
            source.fetch(&self.ui, work, done);
        }
    }

    /// Loads the types and every record: a reference can point to a record of any type.
    pub fn load(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let generation = {
            let mut s = lock(&self.shared);
            s.generation += 1;
            s.generation
        };
        ui.show_state(LoadState::Loading);
        ui.show_error("");
        let shared = self.shared.clone();
        self.run(
            |api, token| async move {
                let answer = api.game_types(&token).await?;
                let records = api.game_records(&token).await?;
                Ok((answer, records))
            },
            move |ui, result| {
                let mut s = lock(&shared);
                if s.generation != generation {
                    return;
                }
                match result {
                    Ok((answer, records)) => {
                        s.roles = answer.roles;
                        deliver(&mut s, answer.types, answer.can_edit, records);
                        show_list(ui, &s);
                    }
                    Err(e) => {
                        ui.show_state(LoadState::Error);
                        ui.show_error(&error_text(&e));
                    }
                }
            },
        );
    }

    fn select(&self, id: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = lock(&self.shared);
        s.listing = Listing::from_value(id);
        show_list(&ui, &s);
    }

    fn open(&self, id: Option<Uuid>) {
        let Some(ui) = self.ui.upgrade() else { return };
        {
            let mut s = lock(&self.shared);
            if s.find.is_empty() && matches!(s.listing, Listing::Types | Listing::Fields(_)) {
                // Types are edited as files, so a row only leads further.
                if let Some(ty) = id.and_then(|id| s.type_behind(id)) {
                    s.listing = Listing::Fields(ty);
                    show_list(&ui, &s);
                }
                return;
            }
        }
        let live = {
            let mut s = lock(&self.shared);
            let stored = id.and_then(|id| {
                let row = s.rows.get(&id)?;
                Some((s.release.records.get(&id)?.clone(), row))
            });
            if id.is_some() && stored.is_none() {
                return;
            }
            let live = stored.as_ref().is_some_and(|(_, row)| row.live);
            let ty = match &stored {
                Some((record, _)) => s.release.type_by_id(record.type_id),
                None => s.ty(),
            };
            let mut form = ty.map(|ty| Form::new(ty, stored));
            if let Some(form) = &mut form {
                form.known_roles.clone_from(&s.roles);
            }
            if let (Some(form), Listing::Translate(language)) = (&mut form, &s.listing) {
                form.language.clone_from(language);
            }
            s.form = form;
            ui.show_history("");
            ui.show_form(s.view(id.is_some()));
            live
        };
        self.show_pictures();
        if let Some(id) = id.filter(|_| live) {
            self.show_history(id);
        }
    }

    /// Fetches the versions of the record in the form.
    fn show_history(&self, id: Uuid) {
        let shared = self.shared.clone();
        self.run(
            move |api, token| async move { api.game_history(&token, id).await },
            move |ui, result| {
                let s = lock(&shared);
                let open = s.form.as_ref().and_then(|f| f.record.as_ref());
                if open.is_none_or(|(record, _)| record.id != id) {
                    return;
                }
                match result {
                    Ok(versions) => ui.show_history(&s.history(id, &versions)),
                    Err(e) => ui.show_form_error(&error_text(&e)),
                }
            },
        );
    }

    fn close(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        lock(&self.shared).form = None;
        ui.show_form(None);
    }

    fn change(&self, f: impl FnOnce(&mut Form)) {
        if let Some(form) = lock(&self.shared).form.as_mut() {
            f(form);
        }
    }

    /// Draws the form again, after something changed which fields it has.
    fn show_again(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let form = {
            let s = lock(&self.shared);
            s.view(s.form.as_ref().is_some_and(|f| f.record.is_some()))
        };
        ui.show_form(form);
        self.show_pictures();
    }

    /// Shows the pictures of the form's image fields, and fetches the ones that aren't here yet.
    fn show_pictures(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let images = lock(&self.shared).images();
        for (index, hash) in images {
            if let Some(picture) = lock(&self.shared).pictures.get(&hash) {
                ui.show_picture(index, picture);
                continue;
            }
            let state = Pictures(self.shared.clone());
            let wanted = hash.clone();
            self.run(
                move |api, token| async move {
                    decode_picture(&api.game_image(&token, &hash).await?)
                },
                move |ui, result| match result {
                    Ok(picture) => state.picture_came(ui, &wanted, picture),
                    Err(e) => ui.show_form_error(&error_text(&e)),
                },
            );
        }
    }

    /// Asks for a file, uploads it, and puts it in the field.
    fn choose_image(&self, index: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let Some(target) = ({
            let s = lock(&self.shared);
            let row = s.row_at(index).filter(|_| s.can_edit && !s.saving);
            row.map(|row| row.path)
        }) else {
            return;
        };
        ui.show_form_error("");
        let state = Pictures(self.shared.clone());
        self.run(
            |api, token| async move {
                let Some(bytes) = pick_image().await.map_err(|e| refused(&e))? else {
                    return Ok(None);
                };
                if bytes.len() > IMAGE_MAX {
                    return Err(refused("The image is larger than 5 MB."));
                }
                let picture = decode_picture(&bytes)
                    .map_err(|_| refused("Choose a PNG, JPEG or WebP image."))?;
                let hash = api.upload_game_image(&token, bytes).await?;
                Ok(Some((hash, picture)))
            },
            move |ui, result| match result {
                Ok(None) => {}
                Ok(Some((hash, picture))) => {
                    if let Some(form) = lock(&state.0).form.as_mut() {
                        form.set_image(&target, &hash);
                    }
                    state.picture_came(ui, &hash, picture);
                }
                Err(e) => ui.show_form_error(&error_text(&e)),
            },
        );
    }

    /// Opens every record of the type on screen as a grid.
    fn open_grid(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = lock(&self.shared);
        let Some(ty) = s.ty().filter(|t| s.can_edit && !t.preview) else {
            return;
        };
        let mut records: Vec<&Record> = s.release.records.values().collect();
        records.retain(|r| r.type_id == ty.id);
        records.sort_by(|a, b| a.key.cmp(&b.key));
        let forms = records
            .into_iter()
            .filter_map(|r| Some(Form::new(ty, Some((r.clone(), s.rows.get(&r.id)?)))))
            .collect();
        let grid = Grid::new(&s.release, ty, forms);
        let columns = (0..grid.fields.len()).map(|n| GridColumn {
            label: grid.fields[n].label.clone(),
            help: match grid.fields[n].kind {
                FieldKind::Ref => format!("One of {}", grid.choices(n).join(", ")),
                _ => holds(&grid.fields[n]),
            },
        });
        let columns = columns.collect();
        s.grid = Some(grid);
        s.grid_rows = s.grid_shown();
        ui.show_grid(Some((columns, s.grid_rows.clone())));
        ui.show_grid_state(0, false, "");
    }

    fn close_grid(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = lock(&self.shared);
        if s.saving {
            return;
        }
        s.grid = None;
        s.grid_rows.clear();
        ui.show_grid(None);
    }

    fn change_grid(&self, f: impl FnOnce(&mut Grid) -> Result<(), String>) {
        let mut s = lock(&self.shared);
        if s.saving {
            return;
        }
        let result = s.grid.as_mut().map_or(Ok(()), f);
        if let Some(ui) = self.ui.upgrade() {
            show_grid(&ui, &mut s, &result.err().unwrap_or_default());
        }
    }

    /// Saves every changed record of the grid as a draft, one after another. When one is refused, the ones before it are saved
    /// and the others stay in the grid.
    fn save_grid(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (ready, changed) = {
            let mut s = lock(&self.shared);
            let Some(grid) = s.grid.as_ref().filter(|_| !s.saving && s.can_edit) else {
                return;
            };
            let changed: Vec<(usize, Record, i64, bool)> = grid
                .changed()
                .into_iter()
                .filter_map(|n| {
                    let form = &grid.rows[n];
                    let revision = form.record.as_ref()?.1;
                    Some((n, grid.record(n)?, revision, form.needs_build))
                })
                .collect();
            let ready = grid.ready;
            if changed.is_empty() {
                return;
            }
            if let Some(text) = s.grid_not_ready() {
                show_grid(&ui, &mut s, &text);
                return;
            }
            s.saving = true;
            (ready, changed)
        };
        ui.show_saving(true);
        let (latest, shared) = (self.shared.clone(), self.shared.clone());
        self.run(
            move |api, token| async move {
                if ready {
                    let records = api.game_records(&token).await?;
                    let mut s = lock(&latest);
                    let (types, can_edit) = (s.release.types.clone(), s.can_edit);
                    deliver(&mut s, types, can_edit, records);
                    if let Some(text) = s.grid_not_ready() {
                        return Ok(Some(text));
                    }
                }
                for (row, record, revision, needs_build) in changed {
                    let marks = (ready, needs_build);
                    let revision = api
                        .save_game_record(&token, &record, revision, marks)
                        .await?;
                    if let Some(grid) = lock(&latest).grid.as_mut() {
                        grid.rows[row].record = Some((record, revision));
                    }
                }
                Ok(None)
            },
            move |ui, result| {
                ui.show_saving(false);
                let mut s = lock(&shared);
                s.saving = false;
                let text = match result {
                    Ok(None) => {
                        s.grid = None;
                        s.grid_rows.clear();
                        drop(s);
                        ui.show_grid(None);
                        ui.ask_reload();
                        return;
                    }
                    Ok(Some(text)) => text,
                    Err(e) => {
                        // The first one that is left is the one that was refused.
                        let left = s.grid.as_ref().and_then(|g| g.records().into_iter().next());
                        let name = left.map(|r| format!("{}: ", r.key)).unwrap_or_default();
                        format!("{name}{}", error_text(&e))
                    }
                };
                show_grid(ui, &mut s, &text);
            },
        );
    }

    /// Goes to the text of the page in the form. The form closes, so it must be saved first.
    fn open_page(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let saved = {
            let s = lock(&self.shared);
            let form = s.form.as_ref().filter(|f| !f.changed());
            form.and_then(|f| Some(f.record.as_ref()?.0.id))
        };
        let Some(id) = saved else {
            ui.show_form_error("Save the page first, then open its text.");
            return;
        };
        self.close();
        ui.navigate(&game_page_route(&self.project, id));
    }

    fn confirm(&self, index: i32) {
        self.change_row(index, Form::confirm);
        self.show_again();
    }

    fn act(&self, index: i32, action: &str) {
        if let Some(action) = Action::from_name(action) {
            self.change_row(index, |form, row| form.act(row, action));
            self.show_again();
        }
    }

    fn change_row<R>(&self, index: i32, f: impl FnOnce(&mut Form, &RowAt) -> R) -> Option<R> {
        let mut s = lock(&self.shared);
        let row = s.row_at(index)?;
        s.form.as_mut().map(|form| f(form, &row))
    }

    fn set_field(&self, index: i32, value: String) {
        let Some(ui) = self.ui.upgrade() else { return };
        let other_rows = self.change_row(index, |form, row| form.set(row, &value));
        match (other_rows, usize::try_from(index)) {
            (Some(true), _) => self.show_again(),
            (Some(false), Ok(i)) => ui.show_value(i, &value),
            _ => {}
        }
    }

    fn try_input(&self, index: i32, text: String) {
        let (Some(ui), Ok(index)) = (self.ui.upgrade(), usize::try_from(index)) else {
            return;
        };
        self.change(|form| {
            if form.trial.len() <= index {
                form.trial.resize(index + 1, String::new());
            }
            form.trial[index] = text;
        });
        let lines = lock(&self.shared).preview().0;
        ui.show_preview(lines);
    }

    fn put_on_chart(&self, index: i32, value: f32) {
        let (Some(ui), Ok(index)) = (self.ui.upgrade(), usize::try_from(index)) else {
            return;
        };
        let (lines, curve) = {
            let mut s = lock(&self.shared);
            let s = &mut *s;
            let ty = s
                .form
                .as_ref()
                .and_then(|f| s.release.type_by_id(f.type_id));
            let (Some(ty), true) = (ty.filter(|t| !t.preview), s.can_edit) else {
                return;
            };
            if let (Some(form), Some(field)) = (s.form.as_mut(), ty.field("values")) {
                form.put_number(field, index, value.into());
            }
            (s.preview().0, s.chart())
        };
        ui.show_preview(lines);
        if let Some(curve) = curve {
            ui.show_chart(&curve);
        }
    }

    fn discard(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (id, revision) = {
            let mut s = lock(&self.shared);
            let stored = s.form.as_ref().and_then(|f| f.record.as_ref());
            let Some(target) = stored.map(|(record, revision)| (record.id, *revision)) else {
                return;
            };
            if s.saving {
                return;
            }
            s.saving = true;
            target
        };
        ui.show_form_error("");
        ui.show_saving(true);
        let shared = self.shared.clone();
        self.run(
            move |api, token| async move { api.discard_game_draft(&token, id, revision).await },
            move |ui, result| {
                ui.show_saving(false);
                let mut s = lock(&shared);
                s.saving = false;
                match result {
                    Ok(()) => {
                        s.form = None;
                        drop(s);
                        ui.show_form(None);
                        ui.ask_reload();
                    }
                    Err(e) => ui.show_form_error(&error_text(&e)),
                }
            },
        );
    }

    /// Saves the draft. A draft may have gaps, but one marked ready must pass every check, together with what others have
    /// saved by now.
    fn save(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (ty, form) = {
            let mut s = lock(&self.shared);
            let Some(form) = s.form.clone().filter(|_| !s.saving && s.can_edit) else {
                return;
            };
            let Some(ty) = s.release.type_by_id(form.type_id).cloned() else {
                return;
            };
            if let Some(text) = s.not_ready() {
                ui.show_form(s.view(true));
                ui.show_form_error(&text);
                return;
            }
            s.saving = true;
            (ty, form)
        };
        ui.show_form_error("");
        ui.show_saving(true);
        let shared = self.shared.clone();
        let created = Arc::new(Mutex::new(None::<(Record, i64)>));
        let made = created.clone();
        let latest = self.shared.clone();
        self.run(
            move |api, token| async move {
                if form.ready {
                    let records = api.game_records(&token).await?;
                    let mut s = lock(&latest);
                    let (types, can_edit) = (s.release.types.clone(), s.can_edit);
                    deliver(&mut s, types, can_edit, records);
                    if let Some(text) = s.not_ready() {
                        return Ok(Some(text));
                    }
                }
                let (base, revision) = match form.record.clone() {
                    Some(stored) => stored,
                    None => {
                        let row = api
                            .create_game_record(&token, ty.id, form.key.trim())
                            .await?;
                        let record = row.record().unwrap_or_else(|| blank(&ty));
                        *lock(&made) = Some((record.clone(), row.revision));
                        (record, row.revision)
                    }
                };
                let record = form.filled(base);
                let marks = (form.ready, form.needs_build);
                api.save_game_record(&token, &record, revision, marks)
                    .await?;
                Ok(None)
            },
            move |ui, result| {
                ui.show_saving(false);
                let mut s = lock(&shared);
                s.saving = false;
                match result {
                    Ok(Some(text)) => {
                        ui.show_form(s.view(true));
                        ui.show_form_error(&text);
                    }
                    Ok(None) => {
                        s.form = None;
                        drop(s);
                        ui.show_form(None);
                        ui.ask_reload();
                    }
                    Err(e) => {
                        // The record may exist by now, so the next save changes it instead of making another.
                        if let (Some(form), Some(stored)) = (s.form.as_mut(), lock(&created).take())
                        {
                            form.record = Some(stored);
                        }
                        ui.show_form_error(&error_text(&e));
                    }
                }
            },
        );
    }
}

/// Draws the rows of the grid that changed.
fn show_grid<W: GameWindow>(ui: &W, s: &mut Shared, error: &str) {
    let rows = s.grid_shown();
    for (index, row) in rows.iter().enumerate() {
        if s.grid_rows.get(index) != Some(row) {
            ui.show_grid_row(index, row.clone());
        }
    }
    s.grid_rows = rows;
    if let Some(grid) = &s.grid {
        ui.show_grid_state(grid.changed().len(), grid.can_undo(), error);
    }
}

/// The page's state, for the answers that bring a picture.
struct Pictures(Arc<Mutex<Shared>>);

impl Pictures {
    /// Keeps a picture, and shows it in every field of the open form that has it.
    fn picture_came<W: GameWindow>(
        &self,
        ui: &W,
        hash: &str,
        picture: SharedPixelBuffer<Rgba8Pixel>,
    ) {
        let fields = {
            let mut s = lock(&self.0);
            s.pictures.insert(hash.to_string(), picture.clone());
            s.images()
        };
        for (index, _) in fields.into_iter().filter(|(_, h)| h == hash) {
            ui.show_value(index, hash);
            ui.show_picture(index, &picture);
        }
    }
}

/// The largest image the server takes.
const IMAGE_MAX: usize = 5 * 1024 * 1024;

fn refused(message: &str) -> ClientError {
    ClientError::Api {
        status: 422,
        error: "invalid_field".into(),
        message: message.into(),
    }
}

/// The bytes of an image file the person chooses. None when they cancel.
#[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
async fn pick_image() -> Result<Option<Vec<u8>>, String> {
    let file = rfd::AsyncFileDialog::new()
        .set_title("Choose an image")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
        .pick_file()
        .await;
    Ok(match file {
        Some(file) => Some(file.read().await),
        None => None,
    })
}

/// The browser's or the phone's own picker. One byte more than fits is enough to know that a file is too large.
#[cfg(any(target_arch = "wasm32", target_os = "android"))]
async fn pick_image() -> Result<Option<Vec<u8>>, String> {
    #[cfg(target_arch = "wasm32")]
    return rimelight_platform::web::pick_image(IMAGE_MAX + 1).await;
    #[cfg(target_os = "android")]
    return rimelight_platform::android::pick_image(IMAGE_MAX + 1);
}

#[cfg(target_os = "ios")]
async fn pick_image() -> Result<Option<Vec<u8>>, String> {
    Err("Images can't be chosen on this device yet.".into())
}

/// A type in the list of types.
fn type_row(ty: &TypeDef) -> GameRow {
    let holds = match (ty.cases.len(), ty.fields.len()) {
        (0, 1) => "1 field".into(),
        (0, n) => format!("{n} fields"),
        (1, _) => "1 case".into(),
        (n, _) => format!("{n} cases"),
    };
    GameRow {
        id: ty.id.to_string(),
        name: ty.label.clone(),
        key: ty.name.clone(),
        code: ty
            .codes
            .map(|c| format!("{} to {}", c.from, c.to))
            .unwrap_or_default(),
        status: holds,
        updated_by: match () {
            () if ty.is_shape() => "Part of others",
            () if ty.preview => "Preview",
            () => "",
        }
        .into(),
    }
}

/// The fields of a type, and of each case of a variant.
fn field_rows(ty: &TypeDef) -> Vec<GameRow> {
    let row = |case: Option<&str>, field: &FieldDef| GameRow {
        id: field.id.to_string(),
        name: match case {
            Some(case) => format!("{case}: {}", field.label),
            None => field.label.clone(),
        },
        key: field.name.clone(),
        code: field
            .needed_by
            .iter()
            .map(|need| match need {
                Need::Server => "Server",
                Need::Client => "Client",
                Need::Api => "API",
            })
            .collect::<Vec<_>>()
            .join(", "),
        status: holds(field),
        updated_by: field.group.clone(),
    };
    let mut out: Vec<GameRow> = ty.fields.iter().map(|f| row(None, f)).collect();
    for case in &ty.cases {
        if case.fields.is_empty() {
            out.push(GameRow {
                id: case.id.to_string(),
                name: case.label.clone(),
                key: case.name.clone(),
                code: String::new(),
                status: "Nothing more".into(),
                updated_by: String::new(),
            });
        }
        out.extend(case.fields.iter().map(|f| row(Some(&case.label), f)));
    }
    out
}

/// What a field can hold, in words: "List of Drop, at most 8" or "Whole number, 1 to 99, required".
fn holds(field: &FieldDef) -> String {
    let shape = field.shape.as_deref().unwrap_or("parts");
    let mut kind = match field.kind {
        FieldKind::Text => "Text".into(),
        FieldKind::RichText => "Formatted text".into(),
        FieldKind::Blocks => "The text of a page".into(),
        FieldKind::Formula => "A calculation".into(),
        FieldKind::Integer => "Whole number".into(),
        FieldKind::Decimal => "Number".into(),
        FieldKind::Percent => "Percent".into(),
        FieldKind::Duration => "Seconds".into(),
        FieldKind::DateTime => "Moment".into(),
        FieldKind::Boolean => "Yes or no".into(),
        FieldKind::Colour => "Colour".into(),
        FieldKind::Image => "Image".into(),
        FieldKind::Enum => {
            let options: Vec<&str> = field.options.iter().map(|o| o.label.as_str()).collect();
            format!("One of {}", options.join(", "))
        }
        FieldKind::Ref => format!("Link to {}", field.to.join(" or ")),
        FieldKind::Item => {
            let list = field.items_of.as_deref().unwrap_or_default();
            format!("Link to an item of {list}")
        }
        FieldKind::Struct | FieldKind::Variant => shape.to_string(),
    };
    match (field.repeat, field.levels) {
        (Some(Repeat::Table), Some(levels)) => {
            kind = format!("{kind} for each level, {} to {}", levels.from, levels.to);
        }
        (Some(_), _) => kind = format!("List of {kind}"),
        _ => {}
    }
    let digits = |n| number_digits(field, n);
    let limits = match (field.min.map(digits), field.max.map(digits)) {
        (Some(low), Some(high)) => Some(format!("{low} to {high}")),
        (Some(low), None) => Some(format!("at least {low}")),
        (None, Some(high)) => Some(format!("at most {high}")),
        (None, None) => None,
    };
    let more = [
        limits,
        field.max_length.map(|n| format!("at most {n} characters")),
        field.max_items.map(|n| format!("at most {n} items")),
        field.within.as_ref().map(|key| format!("under {key}")),
        field.translated.then(|| "translated".into()),
        field.required.then(|| "required".into()),
    ];
    std::iter::once(kind)
        .chain(more.into_iter().flatten())
        .collect::<Vec<_>>()
        .join(", ")
}

fn show_list<W: GameWindow>(ui: &W, s: &Shared) {
    let can_add = s.can_edit && s.ty().is_some_and(|t| !t.preview);
    ui.show_types(s.listings(), &s.listing.value(), can_add);
    let finding = !s.find.is_empty();
    let wide = !finding && matches!(s.listing, Listing::Types | Listing::Fields(_));
    let headers = if finding {
        Listing::Nothing.headers()
    } else {
        s.listing.headers()
    };
    ui.show_columns(headers, wide);
    let rows = s.table();
    ui.show_state(if rows.is_empty() {
        LoadState::Empty
    } else {
        LoadState::Loaded
    });
    ui.show_rows(rows);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game_form::Control;
    use serde_json::json;
    use std::collections::BTreeSet;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// Kinds, and fruits that need a name, a kind under kind.fruit and a cap from 1 to 99.
    fn shared() -> Shared {
        let types: Vec<TypeDef> = serde_json::from_value(json!([
            { "id": id(1), "name": "Kind", "class": "kind", "label": "Kind", "plural": "Kinds", "key": "kind", "field": [
                { "id": id(10), "name": "display_name", "label": "Name", "kind": "text", "translated": true, "needed_by": ["client"] },
                { "id": id(11), "name": "parent", "label": "Parent", "kind": "ref", "to": ["Kind"], "needed_by": ["client"] },
            ]},
            { "id": id(2), "name": "Fruit", "class": "entity", "label": "Fruit", "plural": "Fruits", "key": "fruit",
              "codes": { "from": 1, "to": 9 }, "field": [
                { "id": id(20), "name": "display_name", "label": "Name", "kind": "text", "translated": true, "required": true, "max_length": 60, "needed_by": ["client"] },
                { "id": id(21), "name": "kind", "label": "Kind", "kind": "ref", "to": ["Kind"], "within": "kind.fruit", "required": true, "needed_by": ["client"] },
                { "id": id(22), "name": "cap", "label": "Cap", "kind": "integer", "min": 1, "max": 99, "default": 5, "needed_by": ["api"] },
                { "id": id(23), "name": "icon", "label": "Icon", "kind": "image", "needed_by": ["client"] },
            ]},
        ]))
        .unwrap();
        let row = |ty: u128, n: u128, key: &str, code: Option<u32>| GameRecord {
            id: id(n),
            type_id: id(ty),
            key: key.into(),
            code,
            revision: 0,
            body: None,
            ready: false,
            needs_build: false,
            live: false,
            draft: true,
            moved: false,
            updated_by: None,
            hidden: BTreeSet::new(),
        };
        let mut shared = Shared::default();
        deliver(
            &mut shared,
            types,
            true,
            vec![
                row(1, 100, "kind.fruit", None),
                row(1, 101, "kind.tool", None),
                row(2, 200, "fruit.apple", Some(1)),
            ],
        );
        shared.listing = Listing::Type(id(2));
        shared
    }

    /// Types in the row with this label.
    fn typed(shared: &mut Shared, label: &str, text: &str) {
        let row = row(shared, label);
        shared.form.as_mut().unwrap().set(&row, text);
    }

    fn act(shared: &mut Shared, label: &str, action: &str) {
        let row = row(shared, label);
        let action = Action::from_name(action).unwrap();
        shared.form.as_mut().unwrap().act(&row, action);
    }

    fn labels(shared: &Shared) -> Vec<String> {
        let form = shared.view(false).unwrap();
        form.fields.into_iter().map(|f| f.label).collect()
    }

    /// The first row whose label starts with `label`.
    fn row(shared: &Shared, label: &str) -> RowAt {
        let labels = labels(shared);
        let index = labels.iter().position(|l| l.starts_with(label));
        let index = index.unwrap_or_else(|| panic!("no {label} in {labels:?}"));
        shared.row_at(index as i32).unwrap()
    }

    fn open(shared: &mut Shared, record: Option<u128>) {
        let stored = record.map(|n| (shared.release.records[&id(n)].clone(), &shared.rows[&id(n)]));
        let form = Form::new(shared.ty().unwrap(), stored);
        shared.form = Some(form);
    }

    #[test]
    fn the_table_lists_the_chosen_type() {
        let rows = shared().table();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].name.as_str(), rows[0].code.as_str()),
            ("fruit.apple", "#1")
        );
    }

    #[test]
    fn the_status_says_where_a_record_stands() {
        let mut shared = shared();
        let mut status = |live, draft, ready, moved| {
            let row = shared.rows.get_mut(&id(200)).unwrap();
            (row.live, row.draft, row.ready, row.moved) = (live, draft, ready, moved);
            open(&mut shared, Some(200));
            (
                shared.table().swap_remove(0).status,
                shared.view(false).unwrap().discard,
            )
        };
        assert_eq!(
            status(false, true, false, false),
            ("Draft".into(), "Delete")
        );
        assert_eq!(
            status(true, true, true, false),
            ("Ready".into(), "Discard draft")
        );
        assert_eq!(
            status(true, true, false, true),
            ("Live changed".into(), "Discard draft")
        );
        assert_eq!(status(true, false, false, false), ("Live".into(), ""));
    }

    #[test]
    fn the_form_follows_the_type() {
        let mut shared = shared();
        open(&mut shared, Some(200));
        let form = shared.view(true).unwrap();
        let labels: Vec<_> = form.fields.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels, ["Name", "Kind", "Cap", "Icon"]);
        // Only the kinds the field allows, and no "None" for a required field.
        assert_eq!(
            form.fields[1].options,
            [(id(100).to_string(), "kind.fruit".to_string())]
        );
        assert_eq!(form.fields[2].value, "5", "the default shows");
        assert_eq!(form.fields[0].error, "it needs a value");
        assert_eq!(form.fields[2].error, "");
    }

    #[test]
    fn typing_changes_only_what_was_typed() {
        let mut shared = shared();
        open(&mut shared, Some(200));
        typed(&mut shared, "Name", "Apple");
        typed(&mut shared, "Kind", &id(100).to_string());
        assert_eq!(shared.problems(), Default::default());
        let form = shared.form.as_ref().unwrap();
        let record = form.filled(form.record.as_ref().unwrap().0.clone());
        assert_eq!(record.values[&id(20)], json!({ "text": { "en": "Apple" } }));
        assert!(
            !record.values.contains_key(&id(22)),
            "a default isn't stored"
        );

        typed(&mut shared, "Cap", "100");
        assert_eq!(shared.problems().0[&id(22)], "must be at most 99");
        typed(&mut shared, "Cap", "ten");
        assert_eq!(shared.problems().0[&id(22)], "must be a whole number");
    }

    #[test]
    fn a_translation_is_checked_again_when_the_english_changes() {
        let mut shared = shared();
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        let name = json!({ "text": { "en": "Apple", "es": "Manzana", "pt-BR": "Maçã" } });
        apple.values.insert(id(20), name);
        open(&mut shared, Some(200));
        typed(&mut shared, "Name", "Red apple");
        shared.form.as_mut().unwrap().language = "es".into();
        let form = shared.view(false).unwrap();
        assert_eq!(form.fields.len(), 1, "only the translated fields");
        assert_eq!(form.fields[0].help, "English: Red apple");
        assert_eq!(
            (form.fields[0].value.as_str(), form.fields[0].check),
            ("Manzana", true)
        );

        // One is translated again and the other is kept as it is.
        typed(&mut shared, "Name", "Manzana roja");
        assert!(!shared.view(false).unwrap().fields[0].check);
        shared.form.as_mut().unwrap().language = "pt-BR".into();
        let name = row(&shared, "Name");
        shared.form.as_mut().unwrap().confirm(&name);
        let form = shared.form.as_ref().unwrap();
        let record = form.record.as_ref().unwrap().0.clone();
        assert_eq!(
            form.filled(record).values[&id(20)],
            json!({ "text": { "en": "Red apple", "es": "Manzana roja", "pt-BR": "Maçã" } })
        );
    }

    #[test]
    fn a_new_record_is_checked_before_it_has_an_id() {
        let mut shared = shared();
        open(&mut shared, None);
        assert_eq!(shared.view(false).unwrap().title, "New fruit");
        shared.form.as_mut().unwrap().key = "fruit.apple".into();
        typed(&mut shared, "Name", "Apple");
        typed(&mut shared, "Kind", &id(100).to_string());
        let (fields, others) = shared.problems();
        assert!(fields.is_empty());
        assert_eq!(others, ["another record has this key"]);
        shared.form.as_mut().unwrap().key = "fruit.pear".into();
        assert_eq!(shared.problems(), Default::default());
    }

    /// Quests with steps that players' progress names, rewards of two shapes, gold per level, and links between steps.
    fn quests() -> Shared {
        let types: Vec<TypeDef> = serde_json::from_value(json!([
            { "id": id(1), "name": "Quest", "class": "entity", "label": "Quest", "plural": "Quests", "key": "quest", "field": [
                { "id": id(10), "name": "steps", "label": "Steps", "kind": "struct", "shape": "Step", "repeat": "kept_list", "needed_by": ["server"] },
                { "id": id(11), "name": "gold", "label": "Gold", "kind": "decimal", "places": 1, "repeat": "table",
                  "levels": { "from": 1, "to": 3 }, "needed_by": ["server"] },
                { "id": id(12), "name": "reward", "label": "Reward", "kind": "variant", "shape": "Reward", "needed_by": ["server"] },
            ]},
            { "id": id(2), "name": "Step", "class": "struct", "label": "Step", "field": [
                { "id": id(20), "name": "text", "label": "Text", "kind": "text", "translated": true, "required": true, "needed_by": ["client"] },
                { "id": id(21), "name": "next", "label": "Next", "kind": "item", "items_of": "steps", "needed_by": ["server"] },
                { "id": id(22), "name": "wait", "label": "Wait", "kind": "duration", "needed_by": ["server"] },
            ]},
            { "id": id(3), "name": "Reward", "class": "variant", "label": "Reward", "case": [
                { "id": id(30), "name": "gold", "label": "Gold", "field": [
                    { "id": id(31), "name": "amount", "label": "Amount", "kind": "integer", "required": true, "needed_by": ["server"] } ]},
                { "id": id(32), "name": "nothing", "label": "Nothing" },
            ]},
        ]))
        .unwrap();
        let mut shared = Shared::default();
        let row = GameRecord {
            id: id(100),
            type_id: id(1),
            key: "quest.first".into(),
            live: true,
            ..GameRecord::default()
        };
        deliver(&mut shared, types, true, vec![row]);
        open(&mut shared, Some(100));
        shared
    }

    fn value(shared: &Shared, field: u128) -> Value {
        let form = shared.form.as_ref().unwrap();
        form.values.get(&id(field)).cloned().unwrap_or(Value::Null)
    }

    #[test]
    fn staff_only_parts_can_be_limited_to_roles() {
        let mut shared = quests();
        shared.form.as_mut().unwrap().known_roles = vec!["game_editor".into(), "hr".into()];
        let shown = |shared: &Shared, label: &str| {
            let fields = shared.view(false).unwrap().fields;
            fields
                .into_iter()
                .find(|f| f.label.starts_with(label))
                .unwrap()
        };
        let give = |shared: &mut Shared, label: &str| {
            let row = row(shared, label);
            shared.form.as_mut().unwrap().toggle_role(Some(&row), "hr");
        };
        act(&mut shared, "Steps", "add");
        for (label, field) in [("Gold", true), ("1. ", false)] {
            assert!(!shown(&shared, label).actions.roles);
            act(&mut shared, label, "mark");
            act(&mut shared, label, "mark");
            assert!(shown(&shared, label).actions.roles, "{label} is staff only");
            act(&mut shared, label, "roles");
            assert_eq!(shown(&shared, label).roles.len(), 2);
            give(&mut shared, label);
            assert_eq!(shown(&shared, label).limited, "Only for: HR");
            let form = shared.form.as_ref().unwrap();
            let record = form.filled(form.record.as_ref().unwrap().0.clone());
            let saved = record.canonical().unwrap();
            assert_eq!(saved.contains(r#""limits":{"#), field, "{saved}");
            assert!(saved.contains(r#"["hr"]"#));
            // Showing it to everyone again takes the roles away.
            act(&mut shared, label, "mark");
            assert_eq!(shown(&shared, label).limited, "");
        }
    }

    #[test]
    fn what_is_hidden_is_named_but_not_missed() {
        let mut shared = shared();
        let body = json!({ "id": id(200), "type": id(2), "key": "fruit.apple", "code": 1, "values": {},
            "marks": { id(20).to_string(): "internal" }, "limits": { id(20).to_string(): ["hr"] } });
        let row = shared.rows.get_mut(&id(200)).unwrap();
        row.body = Some(body.to_string());
        row.hidden.insert(id(20));
        let (types, rows) = (shared.release.types.clone(), shared.rows.values().cloned());
        let rows = rows.collect();
        deliver(&mut shared, types, true, rows);
        open(&mut shared, Some(200));
        let form = shared.view(true).unwrap();
        assert_eq!(form.fields[0].limited, "Only for: HR");
        assert_eq!((form.fields[0].error.as_str(), form.discard), ("", ""));
        assert!(!form.fields[0].actions.mark);
        assert_eq!(form.note, "");
    }

    #[test]
    fn parts_are_edited_where_they_are() {
        let mut shared = quests();
        assert_eq!(labels(&shared), ["Steps", "Gold", "Reward"]);
        act(&mut shared, "Steps", "add");
        typed(&mut shared, "Text", "Talk");
        typed(&mut shared, "Wait", "1.5");
        act(&mut shared, "1. ", "fold");
        act(&mut shared, "Steps", "add");
        typed(&mut shared, "Text", "Listen");
        assert_eq!(
            labels(&shared)[..3],
            [
                "Steps: 2",
                "1. Text Talk; Wait 1.5 seconds",
                "2. Text Listen"
            ]
        );
        let steps = value(&shared, 10);
        assert_eq!(steps[0]["value"][id(22).to_string()], 1500);

        // The second step leads back to the first.
        let next = shared.view(false).unwrap().fields;
        let next = next.iter().find(|f| f.label == "Next").unwrap();
        assert_eq!(next.options[1].1, "1. Text Talk; Wait 1.5 seconds");
        let first = next.options[1].0.clone();
        typed(&mut shared, "Next", &first);
        assert_eq!(shared.problems(), Default::default());

        act(&mut shared, "2. ", "up");
        assert_eq!(value(&shared, 10)[1]["id"], json!(first));
        act(&mut shared, "2. ", "remove");
        let (fields, _) = shared.problems();
        assert!(fields[&id(10)].contains("doesn't exist"), "{fields:?}");
    }

    #[test]
    fn a_variant_shows_the_fields_of_its_case() {
        let mut shared = quests();
        typed(&mut shared, "Reward", &id(30).to_string());
        assert_eq!(labels(&shared), ["Steps", "Gold", "Reward", "Amount"]);
        assert_eq!(shared.problems().0[&id(12)], "Amount: it needs a value");
        typed(&mut shared, "Amount", "5");
        assert_eq!(shared.problems(), Default::default());
        typed(&mut shared, "Reward", &id(32).to_string());
        assert_eq!(value(&shared, 12), json!({ "case": id(32), "values": {} }));
        typed(&mut shared, "Reward", "");
        assert_eq!(value(&shared, 12), Value::Null);
    }

    #[test]
    fn numbers_per_level_are_typed_in_one_box() {
        let mut shared = quests();
        typed(&mut shared, "Gold", "1\n2.5\n10");
        assert_eq!(value(&shared, 11), json!([10, 25, 100]));
        let shown = shared.view(false).unwrap().fields.swap_remove(1);
        assert_eq!(
            (shown.control, shown.value.as_str()),
            (Control::Lines, "1\n2.5\n10")
        );
        typed(&mut shared, "Gold", "1 2");
        assert_eq!(
            shared.problems().0[&id(11)],
            "must have a value for each level from 1 to 3"
        );
        typed(&mut shared, "Gold", "1 2.55 3");
        assert_eq!(
            shared.problems().0[&id(11)],
            "level 2: must be a number with at most 1 decimal place"
        );
    }

    #[test]
    fn a_live_step_is_retired_instead_of_removed() {
        let mut shared = quests();
        let step = json!([{ "id": id(200), "value": { (id(20).to_string()): { "text": { "en": "Talk" } } } }]);
        let quest = shared.release.records.get_mut(&id(100)).unwrap();
        quest.values.insert(id(10), step);
        open(&mut shared, Some(100));
        let actions = shared.view(false).unwrap().fields[1].actions;
        assert!(actions.retire && !actions.remove);
        act(&mut shared, "1. ", "retire");
        assert_eq!(value(&shared, 10)[0]["retired"], true);

        // A translation shows only the texts.
        act(&mut shared, "1. ", "fold");
        shared.form.as_mut().unwrap().language = "es".into();
        assert_eq!(labels(&shared), ["Steps: 1", "1. Text Talk", "Text"]);
    }

    #[test]
    fn a_preview_can_only_be_looked_at() {
        let mut shared = shared();
        shared.release.types[1].preview = true;
        open(&mut shared, Some(200));
        let form = shared.view(false).unwrap();
        assert!(!form.can_edit && form.discard.is_empty() && !form.note.is_empty());
        assert_eq!(shared.table()[0].status, "Preview");
    }

    #[test]
    fn drafts_say_what_is_in_their_way() {
        let mut shared = shared();
        shared.listing = Listing::Drafts;
        for (n, row) in shared.rows.values_mut().enumerate() {
            (row.draft, row.live, row.ready) = (true, false, n == 2);
        }
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        apple
            .values
            .insert(id(20), json!({ "text": { "en": "Apple" } }));
        apple.values.insert(id(21), json!(id(100)));
        let status = |shared: &Shared| {
            let rows = shared.table();
            let row = rows.into_iter().find(|r| r.key == "fruit.apple");
            row.unwrap().status
        };
        assert!(
            status(&shared).starts_with("Waits for "),
            "{}",
            status(&shared)
        );
        shared.rows.get_mut(&id(100)).unwrap().ready = true;
        assert_eq!(status(&shared), "Ready");
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        apple.values.insert(id(22), json!("many"));
        assert_eq!(status(&shared), "1 problem");
    }

    #[test]
    fn a_ready_draft_cannot_break_what_others_have_ready() {
        let mut shared = shared();
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        let name = json!({ "text": { "en": "Apple" } });
        apple.values.insert(id(20), name);
        apple.values.insert(id(21), json!(id(100)));
        open(&mut shared, Some(100));
        assert_eq!(shared.breaks(), Vec::<String>::new());
        shared.form.as_mut().unwrap().retired = true;
        assert_eq!(shared.breaks(), Vec::<String>::new(), "it isn't ready yet");
        shared.rows.get_mut(&id(200)).unwrap().ready = true;
        let text = shared.breaks().join(". ");
        assert!(
            text.contains("fruit.apple") && text.contains("retired"),
            "{text}"
        );
    }

    #[test]
    fn a_search_covers_every_type() {
        let mut shared = shared();
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        let name = json!({ "text": { "en": "Red Apple", "pt-BR": "Maçã" } });
        apple.values.insert(id(20), name);
        apple.values.insert(id(21), json!(id(100)));
        let mut found = |text: &str| -> Vec<String> {
            shared.find = text.into();
            shared.table().into_iter().map(|r| r.key).collect()
        };
        assert_eq!(found("fruit"), ["fruit.apple", "kind.fruit"]);
        assert_eq!(found("maçã"), ["fruit.apple"]);
        assert_eq!(found("#1"), ["fruit.apple"]);
        assert_eq!(found("0000"), Vec::<String>::new(), "ids aren't words");
    }

    #[test]
    fn types_can_be_looked_through() {
        let mut shared = shared();
        shared.listing = Listing::from_value("types");
        let rows = shared.table();
        assert_eq!(
            (rows[1].key.as_str(), rows[1].code.as_str()),
            ("Fruit", "1 to 9")
        );
        assert_eq!(rows[1].status, "4 fields");
        let ty = shared.type_behind(id(2)).unwrap();
        shared.listing = Listing::from_value(&Listing::Fields(ty).value());
        assert_eq!(shared.listing, Listing::Fields(id(2)));
        let held: Vec<String> = shared.table().into_iter().map(|r| r.status).collect();
        assert_eq!(
            held,
            [
                "Text, at most 60 characters, translated, required",
                "Link to Kind, under kind.fruit, required",
                "Whole number, 1 to 99",
                "Image",
            ]
        );
        assert_eq!(shared.listings().last().unwrap().1, "Fields of Fruit");
        assert_eq!(shared.type_behind(id(22)), None, "a number has no parts");
    }

    #[test]
    fn a_language_lists_what_is_left_to_translate() {
        let mut shared = shared();
        shared.listing = Listing::from_value("translate es");
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        apple
            .values
            .insert(id(20), json!({ "text": { "en": "Apple" } }));
        assert_eq!(shared.table()[0].status, "1 to translate");
        let apple = shared.release.records.get_mut(&id(200)).unwrap();
        let text = json!({ "text": { "en": "Red apple", "es": "Manzana" }, "check": ["es"] });
        apple.values.insert(id(20), text);
        assert_eq!(shared.table()[0].status, "1 to check");
    }

    #[test]
    fn history_says_what_each_version_changed() {
        let shared = shared();
        let version = |name: &str, cap: i64| {
            let mut record = shared.release.records[&id(200)].clone();
            record.values.insert(id(22), json!(cap));
            GameVersion {
                version: name.into(),
                live_at: "2026-12-24T10:00:00.000Z".into(),
                made_by: Some("Ada".into()),
                body: record.canonical().unwrap(),
            }
        };
        assert_eq!(
            shared.history(id(200), &[version("0.1.1", 9), version("0.1.0", 5)]),
            "0.1.1, 24 December 2026, Ada\nCap: 5 → 9\n\n0.1.0, 24 December 2026, Ada\nFirst version"
        );
    }

    /// Three fruits in a grid, with caps of 10, 15 and the default 5.
    fn grid() -> Shared {
        let mut shared = shared();
        for (n, key, cap) in [
            (200, "fruit.apple", Some(10)),
            (201, "fruit.pear", Some(15)),
            (202, "fruit.plum", None),
        ] {
            let mut record = shared.release.records[&id(200)].clone();
            (record.id, record.key) = (id(n), key.into());
            record.code = Some(n as u32 - 199);
            record
                .values
                .insert(id(20), json!({ "text": { "en": key } }));
            record.values.insert(id(21), json!(id(100)));
            record.values.remove(&id(22));
            record
                .values
                .extend(cap.map(|cap: i64| (id(22), json!(cap))));
            let mut row = shared.rows[&id(200)].clone();
            row.id = record.id;
            shared.rows.insert(row.id, row);
            shared.release.records.insert(record.id, record);
        }
        let ty = shared.ty().unwrap();
        let fruits = shared
            .release
            .records
            .values()
            .filter(|r| r.type_id == ty.id);
        let forms = fruits.map(|r| Form::new(ty, Some((r.clone(), &shared.rows[&r.id]))));
        let grid = Grid::new(&shared.release, ty, forms.collect());
        shared.grid = Some(grid);
        shared
    }

    fn caps(shared: &Shared) -> Vec<String> {
        shared
            .grid_shown()
            .into_iter()
            .map(|r| r.cells[2].text.clone())
            .collect()
    }

    #[test]
    fn a_grid_changes_many_records_at_once() {
        let mut shared = grid();
        let labels: Vec<_> = shared
            .grid
            .as_ref()
            .unwrap()
            .fields
            .iter()
            .map(|f| f.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["Name", "Kind", "Cap"],
            "an image doesn't fit in a cell"
        );
        assert_eq!(caps(&shared), ["10", "15", "5"]);
        let put = |shared: &mut Shared, at, size, text: &str, pasted| {
            shared.grid.as_mut().unwrap().put(at, size, text, pasted)
        };

        // Half a step rounds up, and a default counts as a value.
        put(&mut shared, (0, 2), (3, 1), "*1.1", false).unwrap();
        assert_eq!(caps(&shared), ["11", "17", "6"]);
        put(&mut shared, (0, 2), (2, 1), "+-1", false).unwrap();
        assert_eq!(caps(&shared), ["10", "16", "6"]);
        assert_eq!(shared.grid.as_ref().unwrap().changed(), [1, 2]);
        shared.grid.as_mut().unwrap().undo();
        shared.grid.as_mut().unwrap().undo();
        assert!(shared.grid.as_ref().unwrap().changed().is_empty());

        // A table from a spreadsheet, with a quoted cell. Copying gives the same table back.
        let table = "\"A \"\"red\"\" one\"\tKIND.fruit\t20\r\nPear\tkind.fruit\t30\r\n";
        put(&mut shared, (0, 0), (1, 1), table, true).unwrap();
        assert_eq!(caps(&shared), ["20", "30", "5"]);
        let grid = shared.grid.as_ref().unwrap();
        assert_eq!(
            grid.records()[0].values[&id(20)],
            json!({ "text": { "en": "A \"red\" one" } })
        );
        assert_eq!(grid.records()[0].values[&id(21)], json!(id(100)));
        let copied = grid.copy((0, 0), (2, 3));
        assert_eq!(
            copied,
            "\"A \"\"red\"\" one\"\tkind.fruit\t20\nPear\tkind.fruit\t30"
        );

        // One bad cell, or a table that is too long, changes nothing.
        let error = put(&mut shared, (0, 2), (1, 1), "1\nten\n3", true).unwrap_err();
        assert!(
            error.contains("fruit.pear, Cap: “ten” isn't a number"),
            "{error}"
        );
        assert!(put(&mut shared, (1, 2), (1, 1), "1\n2\n3", true).is_err());
        assert!(put(&mut shared, (0, 1), (1, 1), "kind.tool", false).is_err());
        assert_eq!(caps(&shared), ["20", "30", "5"]);
        // One value fills the block, and the checks say what is wrong with it.
        put(&mut shared, (0, 2), (3, 1), "100", true).unwrap();
        assert_eq!(caps(&shared), ["100", "100", "100"]);
        assert_eq!(shared.grid_shown()[1].cells[2].error, "must be at most 99");
        assert_eq!(shared.grid_not_ready(), None);
        shared.grid.as_mut().unwrap().ready = true;
        assert!(
            shared
                .grid_not_ready()
                .unwrap()
                .contains("must be at most 99")
        );
    }

    #[test]
    fn the_form_previews_what_players_see() {
        let mut shared = shared();
        open(&mut shared, Some(200));
        typed(&mut shared, "Name", "Apple");
        assert_eq!(shared.view(false).unwrap().preview, []);
        let mut lines = |place: &'static str, mark| {
            let form = shared.form.as_mut().unwrap();
            (form.place, form.mark) = (place, mark);
            let lines = shared.view(false).unwrap().preview;
            lines
                .into_iter()
                .map(|l| format!("{}{}", l.label, l.text))
                .collect::<Vec<_>>()
        };
        assert_eq!(lines("wiki", None), ["Apple", "Fruit", "Cap5"]);
        assert_eq!(
            lines("game", None),
            ["Apple", "Fruit"],
            "the game doesn't get the cap"
        );
        assert_eq!(lines("wiki", Some(Mark::Internal)).len(), 1);
    }

    #[test]
    fn a_formula_is_tried_and_a_curve_is_drawn() {
        let mut shared = shared();
        let part = |n: u128, name: &str, fields: Value| json!({ "id": id(n), "name": name, "class": "struct", "label": name, "field": fields });
        let list = |n: u128, name: &str, shape: &str| json!({ "id": id(n), "name": name, "label": name, "kind": "struct", "shape": shape, "repeat": "list" });
        let number = |n: u128, name: &str| json!({ "id": id(n), "name": name, "label": name, "kind": "decimal", "places": 2 });
        let name =
            |n: u128| json!({ "id": id(n), "name": "name", "label": "Name", "kind": "text" });
        let types: Vec<TypeDef> = serde_json::from_value(json!([
            { "id": id(900), "name": "Curve", "class": "curve", "label": "Curve", "plural": "Curves", "key": "curve", "field": [
                { "id": id(901), "name": "first_level", "label": "First", "kind": "integer", "default": 1 },
                { "id": id(902), "name": "values", "label": "Numbers", "kind": "decimal", "places": 1, "min": 0, "repeat": "list" },
            ]},
            { "id": id(910), "name": "Formula", "class": "formula", "label": "Formula", "plural": "Formulas", "key": "formula", "field": [
                { "id": id(911), "name": "expression", "label": "Calculation", "kind": "formula" },
                { "id": id(912), "name": "places", "label": "Places", "kind": "integer", "default": 1 },
                list(913, "inputs", "Input"), list(914, "curves", "Used"), list(915, "cases", "Case"),
            ]},
            part(920, "Input", json!([name(921)])),
            part(930, "Used", json!([name(931), { "id": id(932), "name": "curve", "label": "Curve", "kind": "ref", "to": ["Curve"] }])),
            part(940, "Case", json!([list(941, "values", "Given"), number(942, "expected")])),
            part(950, "Given", json!([{ "id": id(951), "name": "input", "label": "Input", "kind": "item", "items_of": "inputs" }, number(952, "value")])),
        ]))
        .unwrap();
        shared.release.types.extend(types);
        let item = |n: u128, value: Value| json!({ "id": id(n), "value": value });
        let mut record = blank(shared.release.type_by_id(id(910)).unwrap());
        record.id = id(960);
        record.values = BTreeMap::from([
            (id(911), json!("force / 4")),
            (
                id(913),
                json!([item(961, json!({ id(921).to_string(): "force" }))]),
            ),
            (
                id(915),
                json!([item(962, json!({ id(942).to_string(): 200 }))]),
            ),
        ]);
        let edit = |shared: &mut Shared, record: Record, place| {
            let ty = shared.release.type_by_id(record.type_id).unwrap();
            let mut form = Form::new(ty, None);
            (form.values, form.place) = (record.values, place);
            shared.form = Some(form);
        };
        edit(&mut shared, record, "try");
        let texts = |shared: &Shared| -> Vec<String> {
            let form = shared.view(false).unwrap();
            assert_eq!(
                (form.trial.len(), form.trial[0].label.as_str()),
                (1, "force")
            );
            form.preview.into_iter().map(|l| l.text).collect()
        };
        let wrong = "Wrong: gives 0, and should give 2";
        assert_eq!(texts(&shared), ["0", "Cases", wrong]);
        shared.form.as_mut().unwrap().trial = vec!["10".into()];
        assert_eq!(texts(&shared), ["2.5", "Cases", wrong]);
        shared.form.as_mut().unwrap().trial = vec!["ten".into()];
        assert_eq!(texts(&shared)[0], "\"ten\" isn't a number");
        assert!(
            shared
                .view(false)
                .unwrap()
                .places
                .iter()
                .any(|p| p.0 == "try")
        );

        let mut curve = blank(shared.release.type_by_id(id(900)).unwrap());
        curve.values =
            BTreeMap::from([(id(902), json!([item(971, json!(10)), item(972, json!(20))]))]);
        edit(&mut shared, curve, "chart");
        let field = shared
            .release
            .types
            .iter()
            .find_map(|t| t.field("values"))
            .unwrap()
            .clone();
        let form = shared.form.as_mut().unwrap();
        form.put_number(&field, 1, 3.26);
        form.put_number(&field, 0, -5.0);
        form.put_number(&field, 9, 1.0);
        let chart = shared.view(false).unwrap().chart.unwrap();
        assert_eq!((chart.first, chart.values), (1.0, vec![0.0, 3.3]));
    }
}
