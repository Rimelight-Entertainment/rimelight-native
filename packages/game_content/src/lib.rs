//! Versioned game content, shared by Space and the `gtc` command-line tool.
//!
//! A [`Release`] is a set of types and records with the languages that are on. [`check()`] says whether it may be released,
//! [`compile()`] turns it into packs, and [`cpp::generate`] writes the game's C++ types. Types are data here: this crate
//! knows no particular game, and its tests use invented content.

pub mod canonical;
mod check;
mod compile;
mod convert;
pub mod cpp;
mod record;
mod review;
mod stage;
mod types;

pub use check::{Problem, Severity, case_of, check, elements, number_digits, number_typed};
pub use compile::{Classified, Compiled, PACK_FORMAT, PackKind, ReleaseClass, classify, compile};
pub use convert::{converted, type_changes};
pub use record::{Mark, Record, Text};
pub use review::{Change, ChangeKind, FieldChange, change, changed_types, changes};
pub use stage::{
    Built, Candidate, DevBuild, Draft, Packed, ReleaseList, ReleasePage, ReleaseRow, Restored,
    Stage, StageError, StagePage, Stored, build, dev_request, moved, pack_up,
};
pub use types::{
    CaseDef, Class, CodeRange, Convert, EnumOption, FieldDef, FieldKind, Levels, Need, Origin,
    Repeat, Token, TypeDef,
};

use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// The source language. It is always on, and a missing translation falls back to it.
pub const SOURCE_LANGUAGE: &str = "en";

/// The integers JavaScript, C++ and Rust all hold exactly: ±(2^53 − 1).
pub const MAX_INTEGER: i64 = 9_007_199_254_740_991;

/// Everything one compile reads.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Release {
    pub types: Vec<TypeDef>,
    pub records: BTreeMap<Uuid, Record>,
    /// The languages that are on, besides English.
    pub languages: Vec<String>,
}

impl Release {
    pub fn type_by_id(&self, id: Uuid) -> Option<&TypeDef> {
        self.types.iter().find(|t| t.id == id)
    }

    pub fn type_by_name(&self, name: &str) -> Option<&TypeDef> {
        self.types.iter().find(|t| t.name == name)
    }

    /// The hash of every image a record has.
    pub fn images(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for record in self.records.values() {
            out.extend(self.images_of(record).into_iter().map(str::to_string));
        }
        out
    }

    /// The image hashes in one record.
    pub fn images_of<'a>(&'a self, record: &'a Record) -> Vec<&'a str> {
        let mut out = Vec::new();
        let fields = self.type_by_id(record.type_id).into_iter();
        for field in fields.flat_map(|t| &t.fields) {
            if let Some(value) = record.values.get(&field.id) {
                check::each_value(&self.types, field, value, &mut |inner, value| {
                    if inner.kind == FieldKind::Image {
                        out.extend(value.as_str());
                    }
                });
            }
        }
        out
    }

    /// The hash of what the release contains: every record id with the hash of its contents, in id order.
    pub fn content_hash(&self) -> Result<String, canonical::Error> {
        let mut lines = String::new();
        for (id, record) in &self.records {
            lines.push_str(&format!("{id} {}\n", record.hash()?));
        }
        Ok(canonical::sha256(lines.as_bytes()))
    }
}
