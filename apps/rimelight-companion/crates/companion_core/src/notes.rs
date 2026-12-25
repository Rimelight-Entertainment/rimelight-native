//! The patch notes: what the team wrote about a release, and what the compiler found.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::Language;

/// A release in the list of releases, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct Release {
    pub version: String,
    /// `2026-12-24T17:39:29.000Z`.
    pub date: String,
    #[serde(default)]
    pub first: bool,
    /// The team's introduction by language.
    #[serde(default)]
    pub text: BTreeMap<String, String>,
}

/// The notes of one release.
#[derive(Clone, Debug, Deserialize)]
pub struct Notes {
    #[serde(flatten)]
    pub release: Release,
    #[serde(default)]
    changes: Vec<Record>,
}

#[derive(Clone, Debug, Deserialize)]
struct Record {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    address: String,
    /// The change by language.
    #[serde(flatten)]
    texts: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    New,
    Changed,
    Retired,
    Returned,
}

/// Whether a number got better or worse for players.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Buff,
    Nerf,
}

/// A fact that is different: its label, and what it said before and after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub label: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub verdict: Option<Verdict>,
}

/// What a release did to one record.
#[derive(Clone, Debug)]
pub struct Change<'a> {
    pub id: &'a str,
    /// What its type is called in English, such as `Resource node`. The list in `address` tells which type it is.
    pub of: &'a str,
    pub address: &'a str,
    pub name: String,
    pub kind: Kind,
    /// Whether a text or picture is another one.
    pub text: bool,
    pub facts: Vec<Difference>,
}

#[derive(Deserialize)]
struct Written {
    name: String,
    kind: Kind,
    #[serde(default)]
    text: bool,
    /// `[label, before, after]`, and `better` or `worse` when it is one of them.
    #[serde(default)]
    facts: Vec<Vec<Option<String>>>,
}

/// The one of the texts that is in this language, or the English one.
fn in_language<T>(
    texts: impl Iterator<Item = (String, T)> + Clone,
    language: Language,
) -> Option<T> {
    let mut mine = texts.clone();
    mine.find(|(code, _)| Language::from_code(code) == language)
        .or_else(|| texts.into_iter().find(|(code, _)| code == "en"))
        .map(|(_, text)| text)
}

impl Release {
    pub fn intro(&self, language: Language) -> &str {
        let written = self.text.iter().filter(|(_, t)| !t.trim().is_empty());
        in_language(written.map(|(l, t)| (l.clone(), t)), language).map_or("", |t| t.trim())
    }

    /// Year, month and day.
    pub fn day(&self) -> Option<(i32, u32, u32)> {
        let mut parts = self.date.get(..10)?.split('-');
        let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
        Some((year.parse().ok()?, month.parse().ok()?, day.parse().ok()?))
    }
}

impl Notes {
    /// Reads the answer of the website. The error is for the log.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        serde_json::from_slice(bytes).map_err(|e| format!("the notes: {e}"))
    }

    /// The changes in the player's language, in the order of the release.
    pub fn changes(&self, language: Language) -> Vec<Change<'_>> {
        self.changes
            .iter()
            .filter_map(|record| {
                let texts = record.texts.iter().map(|(l, t)| (l.clone(), t));
                let written = Written::deserialize(in_language(texts, language)?).ok()?;
                Some(Change {
                    id: &record.id,
                    of: &record.kind,
                    address: &record.address,
                    name: written.name,
                    kind: written.kind,
                    text: written.text,
                    facts: written.facts.into_iter().filter_map(difference).collect(),
                })
            })
            .collect()
    }
}

fn difference(row: Vec<Option<String>>) -> Option<Difference> {
    let mut row = row.into_iter();
    Some(Difference {
        label: row.next()??,
        before: row.next()?,
        after: row.next()?,
        verdict: match row.next().flatten().as_deref() {
            Some("better") => Some(Verdict::Buff),
            Some("worse") => Some(Verdict::Nerf),
            _ => None,
        },
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const NOTES: &str = r#"{
        "version": "1.2.0", "date": "2026-12-24T17:39:29.000Z", "first": false,
        "text": { "en": " Fruit is cheaper. ", "pt-BR": "" },
        "changes": [
            { "id": "apple", "type": "Item", "address": "items/apple",
              "en": { "name": "Red Apple", "kind": "changed", "text": true,
                      "facts": [["Price", "15 gold", "12 gold", "better"], ["Kind", null, "Fruit"]] },
              "pt-BR": { "name": "Maçã", "kind": "changed", "text": false, "facts": [] } },
            { "id": "ace", "type": "Card", "address": "cards/ace",
              "en": { "name": "Ace", "kind": "new", "text": false, "facts": [] } }
        ] }"#;

    #[test]
    fn notes_are_read_in_the_players_language() {
        let notes = Notes::read(NOTES.as_bytes()).expect("the notes");
        assert_eq!(notes.release.day(), Some((2026, 12, 24)));
        // The Portuguese introduction is empty, so the English one shows.
        assert_eq!(
            notes.release.intro(Language::Portuguese),
            "Fruit is cheaper."
        );
        let english = notes.changes(Language::English);
        assert_eq!(english[0].facts[0].verdict, Some(Verdict::Buff));
        assert_eq!(english[0].facts[1].before, None);
        assert_eq!(english[0].facts[1].verdict, None);
        let portuguese = notes.changes(Language::Portuguese);
        assert_eq!(
            (&*portuguese[0].name, portuguese[0].facts.len()),
            ("Maçã", 0)
        );
        // The card isn't translated.
        assert_eq!(
            (&*portuguese[1].name, portuguese[1].kind),
            ("Ace", Kind::New)
        );
    }
}
