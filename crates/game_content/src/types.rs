//! Types: what a record of each type holds. Written as files in the game's repository and read here as data.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use uuid::Uuid;

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeDef {
    pub id: Uuid,
    /// The code name, in PascalCase. Changing it needs a new build.
    pub name: String,
    pub class: Class,
    pub label: String,
    /// Not for a shape, which has no records.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plural: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// What every key of this type starts with, such as `item` for `item.ore.copper`. Not for a shape.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    /// Whether its records are still made in the game's editor. The copies here can be looked at, and are never released.
    #[serde(default, skip_serializing_if = "is_false")]
    pub preview: bool,
    /// The player codes the server hands out for this type. None for records players never look up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codes: Option<CodeRange>,
    /// Structs only: how one reads, such as `{item} x{amount}`. The other values it has follow with their labels. Without
    /// it, every value has its label.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reads: String,
    #[serde(rename = "field", default)]
    pub fields: Vec<FieldDef>,
    /// Variants only: the shapes a value can have.
    #[serde(rename = "case", default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<CaseDef>,
}

/// One shape of a variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseDef {
    pub id: Uuid,
    /// The code name, in snake_case. Changing it needs a new build.
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// How a value of this shape reads. See [`TypeDef::reads`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reads: String,
    #[serde(rename = "field", default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldDef>,
}

impl TypeDef {
    /// Whether this describes a part of a record instead of records.
    pub fn is_shape(&self) -> bool {
        matches!(self.class, Class::Struct | Class::Variant)
    }

    /// Its own fields and those of its cases.
    pub fn all_fields(&self) -> impl Iterator<Item = &FieldDef> {
        self.fields
            .iter()
            .chain(self.cases.iter().flat_map(|c| &c.fields))
    }

    /// The field with a page's blocks.
    pub fn blocks(&self) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.kind == FieldKind::Blocks)
    }

    pub fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.name == name)
    }

    pub fn field_by_id(&self, id: Uuid) -> Option<&FieldDef> {
        self.fields.iter().find(|f| f.id == id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    /// A category within a type.
    Kind,
    /// One thing in the game.
    Entity,
    /// A table of a value per level, used by other records.
    Curve,
    /// A calculation, with its inputs and worked examples.
    Formula,
    /// Values there is only one of, such as the limits of the estate. The type has a single record.
    Settings,
    /// A text made of blocks, about the record in its `entity` field or on its own. The game never reads it.
    Page,
    /// A part of a record: several fields that belong together.
    Struct,
    /// A part of a record that has one of several shapes.
    Variant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CodeRange {
    pub from: u32,
    pub to: u32,
}

/// Who needs a field's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    /// The game server.
    Server,
    /// The game client.
    Client,
    /// The game API, which gets it in the `rules` pack.
    Api,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    /// One line of text.
    Text,
    /// Several lines with simple formatting.
    RichText,
    Integer,
    /// A number with `places` decimals. It is stored, and limited, as a whole number of its last decimal place.
    Decimal,
    /// The same as a decimal, shown with a percent sign: 12.5 means 12.5%.
    Percent,
    /// Stored in milliseconds.
    Duration,
    /// A moment in UTC, such as `2026-12-24T10:00:00Z`.
    DateTime,
    Boolean,
    Enum,
    /// `#rrggbb`.
    Colour,
    /// The SHA-256 of an image kept with the content.
    Image,
    /// Another record.
    Ref,
    /// An item of a list: of this record's own `items_of`, or of that field in a record of the type in `to`.
    Item,
    /// Several fields, described by the struct named in `shape`.
    Struct,
    /// One of several shapes, described by the variant named in `shape`.
    Variant,
    /// The blocks of a page, as Space's editor writes them. One can be internal, by itself.
    Blocks,
    /// The text of a calculation. Only formulas have one.
    Formula,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Better {
    /// Such as damage.
    More,
    /// Such as a cooldown.
    Less,
}

/// How a field holds more than one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    /// Any number of values, each with an id of its own.
    List,
    /// A list whose items players' progress names. An item that has been live can be retired, but not removed.
    KeptList,
    /// One value for each of `levels`.
    Table,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    pub from: u32,
    pub to: u32,
}

impl Levels {
    pub fn count(self) -> usize {
        (self.to.saturating_sub(self.from) + 1) as usize
    }
}

/// Something a text leaves open, which the game fills in while playing: `{count}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Token {
    pub name: String,
    /// What is shown where the real value isn't known, such as the wiki.
    pub example: String,
}

/// Where a new field takes its value from, once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    /// The id of the field it replaces.
    pub field: Uuid,
    /// Needed when something would be lost, or can't be guessed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convert: Option<Convert>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Convert {
    /// To fewer decimal places, half away from zero.
    Round,
    /// The old number was in seconds.
    Seconds,
    /// The old number was in minutes.
    Minutes,
    /// Keeps the English text and drops the translations.
    English,
    /// Keeps the first item of a list and drops the others.
    First,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldDef {
    pub id: Uuid,
    /// The code name, in snake_case. Changing it needs a new build.
    pub name: String,
    pub label: String,
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// The form section the field sits in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needed_by: Vec<Need>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    /// Text only: whether each language has its own.
    #[serde(default, skip_serializing_if = "is_false")]
    pub translated: bool,
    /// The value of a record that has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    /// Text only: the most characters, in each language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// Whole numbers in a list's parts only: how often an item is picked, compared with the others. The public sees the
    /// sum of the hidden ones, so the chances it can work out are right.
    #[serde(default, skip_serializing_if = "is_false")]
    pub share: bool,
    /// Numbers only: which way is better for players. Patch notes mark a change with it as a buff or a nerf.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub better: Option<Better>,
    /// Whether it only arranges things, such as a place in a list. Pages about the record leave it out.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unshown: bool,
    /// References only: the names of the types it may point to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// References only: the key of a record that the target must be, or sit under through its `parent` field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within: Option<String>,
    /// Enums only.
    #[serde(rename = "option", default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<EnumOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Repeat>,
    /// Tables only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<Levels>,
    /// Lists only: the most items.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u32>,
    /// Decimals and percents only: how many decimals it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub places: Option<u8>,
    /// Structs and variants only: the name of the type that describes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
    /// List items only: the name of the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items_of: Option<String>,
    /// Translated text only.
    #[serde(rename = "token", default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<Token>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Origin>,
}

impl FieldDef {
    pub fn is_text(&self) -> bool {
        matches!(self.kind, FieldKind::Text | FieldKind::RichText)
    }

    pub fn needed(&self, need: Need) -> bool {
        self.needed_by.contains(&need)
    }

    pub fn is_number(&self) -> bool {
        matches!(
            self.kind,
            FieldKind::Integer | FieldKind::Decimal | FieldKind::Percent | FieldKind::Duration
        )
    }

    pub fn is_list(&self) -> bool {
        matches!(self.repeat, Some(Repeat::List | Repeat::KeptList))
    }

    pub fn is_shape(&self) -> bool {
        matches!(self.kind, FieldKind::Struct | FieldKind::Variant)
    }

    /// The type that describes a struct or variant field.
    pub fn shape_in<'a>(&self, types: &'a [TypeDef]) -> Option<&'a TypeDef> {
        let name = self.shape.as_ref()?;
        types.iter().find(|t| &t.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnumOption {
    pub id: Uuid,
    /// The code name, in snake_case.
    pub name: String,
    pub label: String,
}

/// The names of `types` that `from` contains, however deep.
pub(crate) fn shapes_within<'a>(types: &'a [TypeDef], from: &TypeDef) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::new();
    let mut open: Vec<&FieldDef> = from.all_fields().collect();
    while let Some(field) = open.pop() {
        if let Some(shape) = field.shape_in(types)
            && found.insert(shape.name.as_str())
        {
            open.extend(shape.all_fields());
        }
    }
    found
}

/// The problems of the type definitions themselves, as sentences that name the type and field.
pub(crate) fn type_problems(types: &[TypeDef]) -> Vec<(Option<Uuid>, String)> {
    let mut out = Vec::new();
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut prefixes = BTreeSet::new();
    let mut ranges: Vec<(&TypeDef, CodeRange)> = Vec::new();
    for ty in types {
        let mut say = |text: String| out.push((Some(ty.id), format!("{}: {text}", ty.name)));
        if !is_pascal(&ty.name) {
            say("the name must be in PascalCase".into());
        }
        if !names.insert(ty.name.as_str()) {
            say("another type has this name".into());
        }
        if !ids.insert(ty.id) {
            say("its id is used twice".into());
        }
        if ty.is_shape() {
            if !ty.key.is_empty() || !ty.plural.is_empty() || ty.codes.is_some() || ty.preview {
                say("it is a part of a record, so it has no plural, key, codes or preview".into());
            }
        } else {
            if ty.plural.is_empty() {
                say("it needs a plural".into());
            }
            if !is_key(&ty.key) || !prefixes.insert(ty.key.as_str()) {
                say(format!(
                    "the key \"{}\" must be lowercase and unique",
                    ty.key
                ));
            }
        }
        if (ty.class == Class::Variant) == ty.cases.is_empty()
            || (ty.class == Class::Variant && !ty.fields.is_empty())
        {
            say("a variant has cases instead of fields, and nothing else has cases".into());
        }
        if let Some(range) = ty.codes {
            if range.from == 0 || range.from > range.to {
                say("its player codes must run from a low to a high number".into());
            }
            if let Some((other, _)) = ranges
                .iter()
                .find(|(_, r)| r.from <= range.to && range.from <= r.to)
            {
                say(format!("its player codes overlap those of {}", other.name));
            }
            ranges.push((ty, range));
        }
        let is_page = ty.class == Class::Page;
        let blocks = ty.all_fields().filter(|f| f.kind == FieldKind::Blocks);
        if blocks.count() != usize::from(is_page) || is_page != ty.blocks().is_some() {
            say("a page has one field with blocks, and nothing else has any".into());
        }
        if is_page {
            if !ty.field("title").is_some_and(|f| f.translated) {
                say("a page needs a translated title".into());
            }
            if ty.fields.iter().any(|f| !f.needed_by.is_empty()) {
                say("the game doesn't read pages, so nothing in one is needed by it".into());
            }
            if ty
                .field("entity")
                .is_some_and(|f| f.kind != FieldKind::Ref || f.repeat.is_some())
            {
                say("the entity of a page is a reference".into());
            }
        }
        if !ty.reads.is_empty() && ty.class != Class::Struct {
            say("only a struct or a case says how it reads".into());
        }
        if let Some(name) = unknown_part(&ty.reads, &ty.fields) {
            say(format!("it reads \"{{{name}}}\", which it doesn't have"));
        }
        if let Err(text) = crate::formula::type_fits(types, ty) {
            say(text);
        }
        if ty.class != Class::Formula && ty.all_fields().any(|f| f.kind == FieldKind::Formula) {
            say("only formulas have the text of one".into());
        }
        fields_problems(types, ty, &ty.fields, &mut ids, &mut say);
        let mut case_names = BTreeSet::new();
        for case in &ty.cases {
            let mut say = |text: String| say(format!("{}: {text}", case.name));
            if !is_snake(&case.name) || !case_names.insert(case.name.as_str()) {
                say("the name must be unique and in snake_case".into());
            }
            if !ids.insert(case.id) {
                say("its id is used twice".into());
            }
            if let Some(name) = unknown_part(&case.reads, &case.fields) {
                say(format!("it reads \"{{{name}}}\", which it doesn't have"));
            }
            fields_problems(types, ty, &case.fields, &mut ids, &mut say);
        }
    }
    out
}

/// The first `{name}` in how a part reads that isn't one of its fields.
fn unknown_part<'a>(reads: &'a str, fields: &[FieldDef]) -> Option<&'a str> {
    reads
        .split('{')
        .skip(1)
        .map(|rest| rest.split('}').next().unwrap_or_default())
        .find(|name| fields.iter().all(|f| f.name != *name))
}

fn fields_problems(
    types: &[TypeDef],
    ty: &TypeDef,
    fields: &[FieldDef],
    ids: &mut BTreeSet<Uuid>,
    say: &mut dyn FnMut(String),
) {
    let mut names = BTreeSet::new();
    for field in fields {
        let mut say = |text: &str| say(format!("{}: {text}", field.name));
        if !is_snake(&field.name) {
            say("the name must be in snake_case");
        }
        if matches!(
            field.name.as_str(),
            "id" | "key"
                | "code"
                | "retired"
                | "not_listed"
                | "case"
                | "mark"
                | "marks"
                | "roles"
                | "limits"
                | "other"
        ) {
            say("every record already has a value with this name");
        }
        if !names.insert(field.name.as_str()) {
            say("another field has this name");
        }
        if !ids.insert(field.id) {
            say("its id is used twice");
        }
        if field.translated && !field.is_text() {
            say("only text can be translated");
        }
        if field.max_length.is_some() && !field.is_text() {
            say("only text has a longest length");
        }
        if (field.min.is_some() || field.max.is_some()) && !field.is_number() {
            say("only a number has a lowest and a highest value");
        }
        if field
            .min
            .zip(field.max)
            .is_some_and(|(low, high)| low > high)
        {
            say("the lowest value is above the highest");
        }
        let mut option_names = BTreeSet::new();
        for option in &field.options {
            if !is_snake(&option.name) || !option_names.insert(option.name.as_str()) {
                say(&format!(
                    "the option \"{}\" must be a unique snake_case name",
                    option.name
                ));
            }
            if !ids.insert(option.id) {
                say(&format!(
                    "the id of option \"{}\" is used twice",
                    option.name
                ));
            }
        }
        if (field.kind == FieldKind::Enum) == field.options.is_empty() {
            say("an enum has options, and nothing else does");
        }
        match field.kind {
            FieldKind::Ref if field.to.is_empty() => {
                say("a reference says which types it points to")
            }
            FieldKind::Ref | FieldKind::Item => {}
            _ if !field.to.is_empty() => say("only a reference points to types"),
            _ => {}
        }
        if field.within.is_some() && field.kind != FieldKind::Ref {
            say("only a reference can be limited to a branch");
        }
        for name in &field.to {
            if !types.iter().any(|t| &t.name == name && !t.is_shape()) {
                say(&format!("there is no type named {name}"));
            }
        }
        // Which record a list item sits in is known only for a type's own fields, so a local one inside a shape is checked
        // in each record instead.
        let owner = match field.to.as_slice() {
            [] if ty.is_shape() => None,
            [] => Some(ty),
            [only] => types.iter().find(|t| &t.name == only),
            _ => None,
        };
        match (field.kind == FieldKind::Item, &field.items_of) {
            (true, Some(list)) => {
                if field.to.len() > 1 {
                    say("a list item is in one type of record");
                }
                if let Some(owner) = owner
                    && !owner
                        .field(list)
                        .is_some_and(|f| f.is_list() && f.is_shape())
                {
                    say(&format!("{} has no list of parts named {list}", owner.name));
                }
            }
            (false, None) => {}
            _ => say("a link to a list item says which list with items_of, and nothing else does"),
        }
        if field.is_shape() {
            let shape = field.shape_in(types);
            let fits = shape.is_some_and(|s| {
                (s.class == Class::Struct) == (field.kind == FieldKind::Struct) && s.is_shape()
            });
            if !fits {
                say("it must name a struct or variant of its kind with shape");
            }
            if let Some(shape) = shape
                && !field.is_list()
                && ty.is_shape()
                && (shape.name == ty.name || shapes_within(types, shape).contains(ty.name.as_str()))
            {
                say("a part can contain itself only in a list");
            }
        } else if field.shape.is_some() {
            say("only a struct or variant has a shape");
        }
        if matches!(field.kind, FieldKind::Decimal | FieldKind::Percent) {
            if !field.places.is_some_and(|p| (1..=6).contains(&p)) {
                say("it needs between 1 and 6 decimal places");
            }
        } else if field.places.is_some() {
            say("only a decimal or percent has decimal places");
        }
        let table = field.repeat == Some(Repeat::Table);
        match field.levels {
            Some(levels) if !table || levels.from > levels.to || levels.count() > 1000 => {
                say("only a table has levels, from a low to a high one, and at most 1000");
            }
            None if table => say("a table needs its levels"),
            _ => {}
        }
        if field.repeat == Some(Repeat::KeptList) && !field.is_shape() {
            say("only structs and variants can be in a kept list");
        }
        if field.better.is_some() && !field.is_number() {
            say("only a number can say which way is better");
        }
        if field.share && !(field.kind == FieldKind::Integer && ty.is_shape() && !table) {
            say("only a whole number in a part can be a share");
        }
        if field.max_items.is_some() && !field.is_list() {
            say("only a list has a most items");
        }
        if field.repeat.is_some() && field.name == "parent" {
            say("a record has one parent");
        }
        let mut tokens = BTreeSet::new();
        for token in &field.tokens {
            if !field.translated || !is_snake(&token.name) || !tokens.insert(token.name.as_str()) {
                say(&format!(
                    "the token \"{}\" must be a unique snake_case name in a translated text",
                    token.name
                ));
            }
        }
        if field.kind == FieldKind::Blocks && field.repeat.is_some() {
            say("blocks are a list already");
        }
        if let Some(default) = &field.default {
            if field.is_shape() || field.repeat.is_some() {
                say("a list, table, struct or variant has no default; its fields can");
            } else if let Err(text) = crate::check::value_fits(types, field, default) {
                say(&format!("the default {text}"));
            }
        }
    }
}

fn is_pascal(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric())
}

pub(crate) fn is_snake(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && !name.ends_with('_')
        && !name.contains("__")
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Whether `key` is dot-separated snake_case words.
pub(crate) fn is_key(key: &str) -> bool {
    key.split('.').all(is_snake)
}
