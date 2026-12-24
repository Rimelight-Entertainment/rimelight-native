//! Game content (`/p/:key/content`): the records of each type, such as items and currencies, and the form that edits a
//! record's draft. The types come from the server, so the form has no field of its own: it draws whatever the type file says.
//! The same Rust checks run here, in `gtc` and before a release.
//!
//! The form itself is in [`crate::game_form`]. An image is uploaded as soon as it is chosen, and the draft holds its hash.

use crate::game_form::{Action, Form, GameField, LANGUAGES, RowAt};
use crate::game_releases::{day_text, shown};
use game_content::{
    FieldDef, FieldKind, Mark, Need, Record, Release, Repeat, SOURCE_LANGUAGE, Severity, TypeDef,
    change, check, number_digits,
};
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
    listing: Listing,
    form: Option<Form>,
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
            let mut text = format!("{}, {}", version.version, day_text(&version.live_at));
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
            language: form.language.clone(),
            discard: match row {
                Some(row) if row.draft && can_edit && row.live => "Discard draft",
                Some(row) if row.draft && can_edit => "Delete",
                _ => "",
            },
            note: if ty.preview {
                "This is a copy. It is still made in the game's editor, and can be changed here once its type moves."
            } else if row.is_some_and(|r| r.moved) {
                "The live version changed after this draft was started. Save to keep the draft, or discard it to start \
                 again from live."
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

    /// The images on screen, as (index, hash).
    fn images(&self) -> Vec<(usize, String)> {
        let form = self.form.as_ref();
        form.map_or_else(Vec::new, |form| form.images(&self.release))
    }

    /// What the row at `index` edits.
    fn row_at(&self, index: i32) -> Option<RowAt> {
        self.form.as_ref()?.row_at(&self.release, index)
    }
}

fn status(ty: &TypeDef, record: &Record, row: &GameRecord) -> &'static str {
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
    }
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
    /// One of [`crate::game_form::LANGUAGES`].
    pub language: String,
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
    /// Shows the picture of an image field.
    fn show_picture(&self, index: usize, picture: &SharedPixelBuffer<Rgba8Pixel>);
    /// Shows the versions of the record in the form.
    fn show_history(&self, text: &str);
    fn show_form_error(&self, text: &str);
    fn show_saving(&self, saving: bool);
    fn ask_reload(&self);
    fn on_reload(&self, f: impl Fn() + 'static);
    fn on_select_type(&self, f: impl Fn(String) + 'static);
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
    fn on_select_language(&self, f: impl Fn(String) + 'static);
    fn on_confirm_text(&self, f: impl Fn(i32) + 'static);
    /// A button of a row, by the row and the name of an [`Action`].
    fn on_row_action(&self, f: impl Fn(i32, String) + 'static);
    fn on_choose_image(&self, f: impl Fn(i32) + 'static);
    fn on_discard(&self, f: impl Fn() + 'static);
}

/// The game content page. Clones share the state.
pub struct Game<W: GameWindow> {
    ui: slint::Weak<W>,
    data: DataCell,
    shared: Arc<Mutex<Shared>>,
}

impl<W: GameWindow> Clone for Game<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the page's callbacks on `ui`. `data` is the session's slot, as the other pages use it.
pub fn wire<W: GameWindow>(ui: &W, data: DataCell) -> Game<W> {
    let page = Game {
        ui: ui.as_weak(),
        data,
        shared: Arc::default(),
    };
    let p = page.clone();
    ui.on_reload(move || p.load());
    let p = page.clone();
    ui.on_select_type(move |id| p.select(&id));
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
            form.mark = match mark.as_str() {
                "not_listed" => Some(Mark::NotListed),
                "internal" => Some(Mark::Internal),
                _ => None,
            }
        });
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
            if matches!(s.listing, Listing::Types | Listing::Fields(_)) {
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
                let Some(bytes) = pick_image().await else {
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

    /// Saves the draft. A draft may have gaps, but one marked ready must pass every check.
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
            let (fields, others) = s.problems();
            if form.ready && !(fields.is_empty() && others.is_empty()) {
                ui.show_form(s.view(true));
                ui.show_form_error(&{
                    let mut text = others;
                    text.push("Fix these before marking it ready".to_string());
                    text.join(". ")
                });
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
        self.run(
            move |api, token| async move {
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
                api.save_game_record(&token, &record, revision, marks).await
            },
            move |ui, result| {
                ui.show_saving(false);
                let mut s = lock(&shared);
                s.saving = false;
                match result {
                    Ok(_) => {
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
async fn pick_image() -> Option<Vec<u8>> {
    let file = rfd::AsyncFileDialog::new()
        .set_title("Choose an image")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
        .pick_file()
        .await?;
    Some(file.read().await)
}

/// There is no file dialog here.
#[cfg(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))]
async fn pick_image() -> Option<Vec<u8>> {
    None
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
    let wide = matches!(s.listing, Listing::Types | Listing::Fields(_));
    ui.show_columns(s.listing.headers(), wide);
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
    use serde_json::{Value, json};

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
}
