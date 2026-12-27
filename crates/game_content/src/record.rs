//! Records: the versioned contents. Values are keyed by field id, so renaming a field changes no stored record.

use crate::canonical;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Who may see a record or a value. Without a mark it is public.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Staff only. The game client never receives it.
    Internal,
    /// The game client receives it with its mark, and no public place lists it.
    NotListed,
}

/// The names of the staff roles that may see something internal. Having one of them is enough. Empty means all staff.
pub type Roles = BTreeSet<String>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: Uuid,
    #[serde(rename = "type")]
    pub type_id: Uuid,
    /// The readable name, such as `item.ore.copper`.
    pub key: String,
    /// The number players see, handed out by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retired: bool,
    /// Whether game code names this record, so a constant is generated for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub used_by_code: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<Mark>,
    /// Who may see the record, when it is internal.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub roles: Roles,
    #[serde(default)]
    pub values: BTreeMap<Uuid, Value>,
    /// Marks on single values, by field id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub marks: BTreeMap<Uuid, Mark>,
    /// Who may see single values, by field id, when they are internal. A person also needs a role of the record's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub limits: BTreeMap<Uuid, Roles>,
}

impl Record {
    /// The exact bytes that are stored and hashed.
    pub fn canonical(&self) -> Result<String, canonical::Error> {
        canonical::to_string(self)
    }

    pub fn hash(&self) -> Result<String, canonical::Error> {
        Ok(canonical::sha256(self.canonical()?.as_bytes()))
    }

    /// The mark on one value: its own, or the whole record's. Internal wins over not listed.
    pub fn mark_of(&self, field: Uuid) -> Option<Mark> {
        match (self.mark, self.marks.get(&field).copied()) {
            (Some(Mark::Internal), _) | (_, Some(Mark::Internal)) => Some(Mark::Internal),
            (record, field) => field.or(record),
        }
    }
}

/// The value of a translated field: a text per language, and the languages whose text must be looked at again because the
/// English changed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    pub text: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check: Vec<String>,
}

impl Text {
    pub fn from_value(value: &Value) -> Option<Self> {
        serde_json::from_value(value.clone()).ok()
    }

    /// The text in `language`, unless it is empty.
    pub fn get(&self, language: &str) -> Option<&str> {
        self.text
            .get(language)
            .map(String::as_str)
            .filter(|t| !t.trim().is_empty())
    }

    /// Changes one language. A new English text marks every other language that has text to be checked; writing a
    /// translation, even the same one again, clears its mark.
    pub fn set(&mut self, language: &str, text: &str) {
        let changed = self.text.get(language).map(String::as_str) != Some(text);
        if text.is_empty() {
            self.text.remove(language);
        } else {
            self.text.insert(language.to_string(), text.to_string());
        }
        self.check.retain(|l| l != language);
        if language == crate::SOURCE_LANGUAGE && changed {
            self.check = self
                .text
                .keys()
                .filter(|l| *l != language)
                .cloned()
                .collect();
        }
    }
}
