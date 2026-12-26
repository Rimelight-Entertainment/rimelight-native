//! The player's Tale C decks: what is in one, whether it fits the rules, the codes that carry one to another computer, and the
//! file they are kept in. A deck names its cards by their id, so names and numbers always come from the game's current content.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::Language;
use crate::notes::Notes;
use crate::online::Build;
use crate::pack::{Library, fold};

/// The most copies of a card that a deck holds. The game has no rule for it yet; this only keeps a code readable.
pub const MOST: u32 = 99;
/// The most different cards in a code.
const MOST_CARDS: u64 = 500;
/// What every code starts with. The digit is the format.
const MARK: &str = "TC1-";

/// What a card is, as the game's content names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CardKind {
    Hero,
    Monster,
    Spell,
    Enchantment,
    Equipment,
    Landmark,
    Saga,
}

impl CardKind {
    pub const ALL: [Self; 7] = [
        Self::Hero,
        Self::Monster,
        Self::Spell,
        Self::Enchantment,
        Self::Equipment,
        Self::Landmark,
        Self::Saga,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Hero => "hero",
            Self::Monster => "monster",
            Self::Spell => "spell",
            Self::Enchantment => "enchantment",
            Self::Equipment => "equipment",
            Self::Landmark => "landmark",
            Self::Saga => "saga",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Hero => language.pick("Hero", "Herói"),
            Self::Monster => language.pick("Monster", "Monstro"),
            Self::Spell => language.pick("Spell", "Feitiço"),
            Self::Enchantment => language.pick("Enchantment", "Encantamento"),
            Self::Equipment => language.pick("Equipment", "Equipamento"),
            Self::Landmark => language.pick("Landmark", "Marco"),
            Self::Saga => "Saga",
        }
    }

    pub fn plural(self, language: Language) -> &'static str {
        match self {
            Self::Hero => language.pick("Heroes", "Heróis"),
            Self::Monster => language.pick("Monsters", "Monstros"),
            Self::Spell => language.pick("Spells", "Feitiços"),
            Self::Enchantment => language.pick("Enchantments", "Encantamentos"),
            Self::Equipment => language.pick("Equipment", "Equipamentos"),
            Self::Landmark => language.pick("Landmarks", "Marcos"),
            Self::Saga => "Sagas",
        }
    }
}

/// The rules of a card that a deck needs. Its name and picture are on its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    /// The player code: the short number a deck code uses. It never changes.
    pub code: Option<u64>,
    pub kind: CardKind,
    /// Only some kinds of cards cost mana.
    pub cost: Option<u32>,
    pub retired: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deck {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hero: Option<String>,
    /// How many of each card, by its id.
    #[serde(default)]
    pub cards: BTreeMap<String, u32>,
    #[serde(default)]
    pub notes: String,
    /// The version of the game the player last checked it against.
    #[serde(default)]
    pub version: String,
    /// The shared deck it is a copy of.
    #[serde(default)]
    pub original: Option<Original>,
    /// Where the player shares it.
    #[serde(default)]
    pub shared: Option<Shared>,
}

/// What a deck was at some moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub name: String,
    pub hero: Option<String>,
    pub cards: BTreeMap<String, u32>,
    pub notes: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Original {
    pub address: String,
    pub revision: u32,
    /// The original as the player last saw it.
    pub seen: Snapshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub address: String,
    /// `everyone`, `link` or `me`.
    pub visibility: String,
    pub tags: Vec<String>,
    /// The deck as it was last sent.
    pub sent: Snapshot,
}

/// What is different between two moments of a deck.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Difference {
    Name,
    /// The hero before and now.
    Hero(Option<String>, Option<String>),
    /// A card, and how many there were and are.
    Card(String, u32, u32),
    Notes,
}

impl Snapshot {
    /// What `now` has different. The version isn't one: it says nothing about the deck itself.
    pub fn differences(&self, now: &Self) -> Vec<Difference> {
        let mut out = Vec::new();
        if self.name != now.name {
            out.push(Difference::Name);
        }
        if self.hero != now.hero {
            out.push(Difference::Hero(self.hero.clone(), now.hero.clone()));
        }
        let count = |of: &Self, id: &str| of.cards.get(id).copied().unwrap_or_default();
        let added = now.cards.keys().filter(|id| !self.cards.contains_key(*id));
        for id in self.cards.keys().chain(added) {
            let (was, is) = (count(self, id), count(now, id));
            if was != is {
                out.push(Difference::Card(id.clone(), was, is));
            }
        }
        if self.notes != now.notes {
            out.push(Difference::Notes);
        }
        out
    }
}

/// A line of a deck: a card, its name, and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub card: &'a Card,
    pub name: &'a str,
    pub count: u32,
}

/// One part of the rules check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    Hero,
    /// There is at least one card.
    Cards,
    /// This many cards aren't in the game any more. None is good.
    Gone(usize),
}

impl Rule {
    pub fn fits(self, deck: &Deck, library: &Library) -> bool {
        match self {
            Self::Hero => deck.hero(library).is_some(),
            Self::Cards => deck.total() > 0,
            Self::Gone(cards) => cards == 0,
        }
    }
}

impl Deck {
    pub fn new(name: &str, version: &str) -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            id: format!("{:x}", since.unwrap_or_default().as_nanos()),
            name: name.to_owned(),
            version: version.to_owned(),
            ..Self::default()
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            name: self.name.clone(),
            hero: self.hero.clone(),
            cards: self.cards.clone(),
            notes: self.notes.clone(),
            version: self.version.clone(),
        }
    }

    /// A shared deck as a deck of its own. A copy remembers its original.
    pub fn from_build(build: &Build) -> Self {
        Self {
            hero: build.hero.clone(),
            cards: build.cards.clone().unwrap_or_default(),
            notes: build.notes.clone().unwrap_or_default(),
            ..Self::new(&build.name, &build.version)
        }
    }

    pub fn copy_of(build: &Build) -> Self {
        let deck = Self::from_build(build);
        let original = Original {
            address: build.address.clone(),
            revision: build.revision,
            seen: deck.snapshot(),
        };
        Self {
            original: Some(original),
            ..deck
        }
    }

    /// Changes this copy as its original changed. What the player changed too stays the player's: the counts of cards are added
    /// up, and a hero, notes or name of the player's own is kept.
    pub fn follow(&mut self, now: &Build) {
        let Some(original) = &mut self.original else {
            return;
        };
        let next = Self::from_build(now).snapshot();
        let was = std::mem::replace(&mut original.seen, next.clone());
        original.revision = now.revision;
        for difference in was.differences(&next) {
            match difference {
                Difference::Name if self.name == was.name => self.name.clone_from(&next.name),
                Difference::Hero(before, now) if self.hero == before => self.hero = now,
                Difference::Notes if self.notes == was.notes => self.notes.clone_from(&next.notes),
                Difference::Card(id, before, now) => {
                    self.add(&id, now.cast_signed() - before.cast_signed());
                }
                _ => {}
            }
        }
    }

    pub fn total(&self) -> u32 {
        self.cards.values().sum()
    }

    pub fn count(&self, card: &str) -> u32 {
        self.cards.get(card).copied().unwrap_or_default()
    }

    /// Changes how many of a card there are. A card with none left is out of the deck.
    pub fn add(&mut self, card: &str, by: i32) {
        let count = self.count(card).saturating_add_signed(by).min(MOST);
        match count {
            0 => self.cards.remove(card),
            count => self.cards.insert(card.to_owned(), count),
        };
    }

    /// The hero, while the game has it.
    pub fn hero<'a>(&self, library: &'a Library) -> Option<&'a Card> {
        let card = library.card(self.hero.as_deref()?)?;
        (card.kind == CardKind::Hero && !card.retired).then_some(card)
    }

    /// The cards the game knows, by cost and then by name. Cards without a cost come last, as in the game's own deck list.
    pub fn lines<'a>(&self, library: &'a Library, language: Language) -> Vec<Line<'a>> {
        let cards = self.cards.iter().filter_map(|(id, count)| {
            Some(Line {
                card: library.card(id)?,
                name: library.name(language, id)?,
                count: *count,
            })
        });
        let mut lines: Vec<Line<'_>> = cards.collect();
        lines.sort_by_cached_key(|line| order_of(line.card, line.name));
        lines
    }

    /// How many cards there are of each cost, from the lowest cost to the highest, with the empty ones between them.
    pub fn curve(&self, library: &Library) -> Vec<(u32, u32)> {
        let mut found: BTreeMap<u32, u32> = BTreeMap::new();
        for (id, count) in &self.cards {
            if let Some(cost) = library.card(id).and_then(|card| card.cost) {
                *found.entry(cost).or_default() += count;
            }
        }
        let ends = found.keys().next().zip(found.keys().next_back());
        ends.map_or_else(Vec::new, |(first, last)| {
            let count = |cost| found.get(&cost).copied().unwrap_or_default();
            (*first..=*last).map(|cost| (cost, count(cost))).collect()
        })
    }

    /// How many cards there are of each kind that is in it.
    pub fn kinds(&self, library: &Library) -> Vec<(CardKind, u32)> {
        let mut found: BTreeMap<CardKind, u32> = BTreeMap::new();
        for (id, count) in &self.cards {
            if let Some(card) = library.card(id) {
                *found.entry(card.kind).or_default() += count;
            }
        }
        found.into_iter().collect()
    }

    pub fn rules(&self, library: &Library) -> Vec<Rule> {
        let gone = |id: &&String| library.card(id).is_none_or(|card| card.retired);
        let gone = self.cards.keys().filter(gone).count();
        let mut rules = vec![Rule::Hero, Rule::Cards];
        if gone > 0 {
            rules.push(Rule::Gone(gone));
        }
        rules
    }

    /// Takes out the cards that the game doesn't have any more.
    pub fn drop_gone(&mut self, library: &Library) {
        self.cards
            .retain(|id, _| library.card(id).is_some_and(|card| !card.retired));
    }

    /// The versions after the one it was made for that changed its hero or one of its cards, newest first. `notes` are newest
    /// first too.
    pub fn changed_in<'a>(&self, notes: &'a [Notes]) -> Vec<&'a Notes> {
        let newer = notes
            .iter()
            .take_while(|n| n.release.version != self.version);
        let mine = |id: &str| self.cards.contains_key(id) || self.hero.as_deref() == Some(id);
        newer
            .filter(|n| !n.release.first)
            .filter(|n| n.changes(Language::English).iter().any(|c| mine(c.id)))
            .collect()
    }

    /// The deck as a code, with its name and cards but without its notes. None when a card has no player code.
    pub fn code(&self, library: &Library) -> Option<String> {
        let number = |id: &str| library.card(id)?.code;
        let mut cards = self
            .cards
            .iter()
            .map(|(id, count)| Some((number(id)?, *count)))
            .collect::<Option<Vec<_>>>()?;
        cards.sort_unstable();
        let hero = match &self.hero {
            Some(id) => number(id)?,
            None => 0,
        };
        let mut bytes = Vec::new();
        put(&mut bytes, hero);
        put(&mut bytes, cards.len() as u64);
        let mut last = 0;
        for (code, count) in cards {
            put(&mut bytes, code - last);
            put(&mut bytes, u64::from(count));
            last = code;
        }
        bytes.extend(self.name.as_bytes());
        bytes.extend(sum(&bytes));
        Some(format!("{MARK}{}", to_letters(&bytes)))
    }

    /// Reads a code into a new deck. Spaces and line breaks around and in it don't matter.
    pub fn from_code(code: &str, library: &Library) -> Result<Self, CodeError> {
        let code: String = code.split_whitespace().collect();
        let letters = code.strip_prefix(MARK).ok_or(CodeError::NotACode)?;
        let bytes = from_letters(letters).ok_or(CodeError::Broken)?;
        let (mut rest, end) = bytes.split_last_chunk::<2>().ok_or(CodeError::Broken)?;
        if sum(rest) != *end {
            return Err(CodeError::Broken);
        }
        let mut next = || take(&mut rest).ok_or(CodeError::Broken);
        let card = |code: u64| library.card_by_code(code).ok_or(CodeError::Unknown);
        let hero = match next()? {
            0 => None,
            code => Some(card(code)?.id.clone()),
        };
        let mut cards = BTreeMap::new();
        let mut last = 0_u64;
        for _ in 0..next()?.min(MOST_CARDS) {
            last = last.checked_add(next()?).ok_or(CodeError::Broken)?;
            let count = u32::try_from(next()?).map_err(|_| CodeError::Broken)?;
            cards.insert(card(last)?.id.clone(), count.clamp(1, MOST));
        }
        let name = String::from_utf8(rest.to_vec()).map_err(|_| CodeError::Broken)?;
        Ok(Self {
            hero,
            cards,
            ..Self::new(&name, &library.version)
        })
    }
}

/// Where a card stands in a list.
pub fn order_of(card: &Card, name: &str) -> (bool, u32, String) {
    (
        card.cost.is_none(),
        card.cost.unwrap_or_default(),
        fold(name),
    )
}

/// Why a code can't be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeError {
    NotACode,
    /// A letter is wrong or missing.
    Broken,
    /// It has a card this version of the game doesn't have.
    Unknown,
}

/// A number in as few bytes as it needs: seven bits in each, and the eighth says that more follow.
fn put(out: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        out.push(number as u8 | 0x80);
        number >>= 7;
    }
    out.push(number as u8);
}

fn take(bytes: &mut &[u8]) -> Option<u64> {
    let mut number = 0;
    for shift in (0..63).step_by(7) {
        let (byte, rest) = bytes.split_first()?;
        *bytes = rest;
        number |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}

/// Two bytes that are different when a letter is wrong or two are swapped (Fletcher's checksum).
fn sum(bytes: &[u8]) -> [u8; 2] {
    let (a, b) = bytes.iter().fold((0_u16, 0_u16), |(a, b), byte| {
        let a = (a + u16::from(*byte)) % 255;
        (a, (a + b) % 255)
    });
    [a as u8, b as u8]
}

/// Letters that are safe in a link and in a chat: six bits each.
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn to_letters(bytes: &[u8]) -> String {
    let mut out = String::new();
    for part in bytes.chunks(3) {
        let bits = part
            .iter()
            .fold(0_u32, |bits, byte| (bits << 8) | u32::from(*byte))
            << (8 * (3 - part.len()));
        for at in 0..=part.len() {
            out.push(char::from(LETTERS[(bits >> (18 - 6 * at)) as usize & 63]));
        }
    }
    out
}

fn from_letters(letters: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for part in letters.as_bytes().chunks(4) {
        if part.len() == 1 {
            return None;
        }
        let mut bits = 0_u32;
        for letter in part {
            let value = LETTERS.iter().position(|l| l == letter)?;
            bits = (bits << 6) | value as u32;
        }
        bits <<= 6 * (4 - part.len());
        out.extend(&bits.to_be_bytes()[1..part.len()]);
    }
    Some(out)
}

/// Something the player makes and keeps on this computer.
pub trait OnShelf: Serialize + DeserializeOwned {
    /// The name of their file.
    const FILE: &'static str;
    fn id(&self) -> &str;
}

impl OnShelf for Deck {
    const FILE: &'static str = "decks";

    fn id(&self) -> &str {
        &self.id
    }
}

/// The player's decks or guides on this computer.
pub struct Shelf<T> {
    path: PathBuf,
    pub all: Vec<T>,
}

impl<T: OnShelf> Shelf<T> {
    /// Reads the ones in `folder`. A file that can't be read is put aside, so the player's work is never written over.
    pub fn load(folder: &Path) -> Self {
        let path = folder.join(format!("{}.json", T::FILE));
        let all = match fs::read(&path) {
            Err(_) => Vec::new(),
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                let since = SystemTime::now().duration_since(UNIX_EPOCH);
                let aside = format!(
                    "{}-broken-{}.json",
                    T::FILE,
                    since.unwrap_or_default().as_secs()
                );
                let _ = fs::rename(&path, folder.join(aside));
                Vec::new()
            }),
        };
        Self { path, all }
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        crate::store::write_json(&self.path, &self.all)
    }

    pub fn get(&self, id: &str) -> Option<&T> {
        self.all.iter().find(|one| one.id() == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut T> {
        self.all.iter_mut().find(|one| one.id() == id)
    }

    /// Puts one first and returns its id.
    pub fn put(&mut self, one: T) -> String {
        let id = one.id().to_owned();
        self.all.insert(0, one);
        id
    }

    pub fn remove(&mut self, id: &str) {
        self.all.retain(|one| one.id() != id);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_copy_takes_what_its_original_changed_and_keeps_its_own() {
        let cards = |cards: &[(&str, u32)]| -> BTreeMap<String, u32> {
            cards.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect()
        };
        let first = Build {
            address: "bcdf2345".to_owned(),
            name: "Pack".to_owned(),
            hero: Some("queen".to_owned()),
            cards: Some(cards(&[("wolf", 3), ("bear", 1)])),
            revision: 1,
            ..Build::default()
        };
        let mut copy = Deck::copy_of(&first);
        copy.add("wolf", 1);
        copy.name = "Mine".to_owned();
        let second = Build {
            name: "Pack 2".to_owned(),
            hero: Some("king".to_owned()),
            cards: Some(cards(&[("wolf", 2), ("bolt", 2)])),
            notes: Some("Play it slowly.".to_owned()),
            revision: 2,
            ..first
        };
        let seen = &copy.original.as_ref().expect("an original").seen;
        let changed = seen.differences(&Deck::from_build(&second).snapshot());
        let hero = |id: &str| Some(id.to_owned());
        let card = |id: &str, was, is| Difference::Card(id.to_owned(), was, is);
        assert_eq!(
            changed,
            [
                Difference::Name,
                Difference::Hero(hero("queen"), hero("king")),
                card("bear", 1, 0),
                card("wolf", 3, 2),
                card("bolt", 0, 2),
                Difference::Notes,
            ]
        );
        copy.follow(&second);
        assert_eq!(copy.cards, cards(&[("wolf", 3), ("bolt", 2)]));
        assert_eq!((copy.name.as_str(), copy.hero), ("Mine", hero("king")));
        assert_eq!(copy.notes, "Play it slowly.");
        assert_eq!(copy.original.expect("an original").revision, 2);
    }

    /// Invented cards: no names or numbers of the game are in this repository.
    fn library() -> Library {
        let mut types = serde_json::Map::new();
        let mut pages = Vec::new();
        let mut add = |id: &str, code: u64, rules: serde_json::Value| {
            let name = id.to_uppercase();
            pages.push(
                json!({ "id": id, "name": name, "address": format!("cards/{id}"), "image": null }),
            );
            types.insert(
                id.to_owned(),
                json!({ "key": id, "code": code, "rules": rules }),
            );
        };
        add("queen", 120_001, json!({ "case": "hero", "life": 20 }));
        add(
            "wolf",
            120_002,
            json!({ "case": "monster", "attack": 1, "health": 1, "mana_cost": 2 }),
        );
        add(
            "bear",
            120_300,
            json!({ "case": "monster", "attack": 4, "health": 4, "mana_cost": 4 }),
        );
        add("bolt", 120_004, json!({ "case": "spell", "mana_cost": 2 }));
        add("sword", 120_005, json!({ "case": "equipment" }));
        let pack = json!({ "format": 1, "types": { "Card": types }, "wiki": { "en": [
            { "type": "Card", "label": "Card", "plural": "Cards", "address": "cards", "pages": pages },
        ] } });
        Library::read(pack.to_string().as_bytes(), "1.2.0").expect("the pack")
    }

    fn deck() -> Deck {
        let mut deck = Deck::new("Forêt", "1.1.0");
        deck.hero = Some("queen".to_owned());
        for (card, count) in [("sword", 1), ("bear", 2), ("wolf", 3), ("bolt", 2)] {
            deck.add(card, count);
        }
        deck
    }

    #[test]
    fn a_deck_counts_and_sorts_its_cards() {
        let (library, mut deck) = (library(), deck());
        let lines = deck.lines(&library, Language::English);
        let lines: Vec<_> = lines.iter().map(|l| (l.name, l.count)).collect();
        assert_eq!(lines, [("BOLT", 2), ("WOLF", 3), ("BEAR", 2), ("SWORD", 1)]);
        assert_eq!(deck.curve(&library), [(2, 5), (3, 0), (4, 2)]);
        assert_eq!(
            deck.kinds(&library),
            [
                (CardKind::Monster, 5),
                (CardKind::Spell, 2),
                (CardKind::Equipment, 1)
            ]
        );
        assert_eq!(deck.total(), 8);
        deck.add("sword", -1);
        deck.add("wolf", -9);
        assert_eq!(deck.cards.len(), 2);
        assert!(Deck::default().curve(&library).is_empty());
    }

    #[test]
    fn the_rules_say_what_is_missing() {
        let (library, mut deck) = (library(), deck());
        let bad = |deck: &Deck| -> Vec<Rule> {
            let rules = deck.rules(&library).into_iter();
            rules.filter(|rule| !rule.fits(deck, &library)).collect()
        };
        assert!(bad(&deck).is_empty());
        deck.add("ghost", 1);
        // A monster can't lead.
        deck.hero = Some("wolf".to_owned());
        assert_eq!(bad(&deck), [Rule::Hero, Rule::Gone(1)]);
        deck.drop_gone(&library);
        assert_eq!(deck.count("ghost"), 0);
        assert_eq!(bad(&Deck::default()), [Rule::Hero, Rule::Cards]);
    }

    #[test]
    fn a_code_brings_the_same_deck_back() {
        let (library, deck) = (library(), deck());
        let code = deck.code(&library).expect("a code");
        // The website has a test with these same invented cards and this same code.
        assert_eq!(code, "TC1-wakHBMKpBwMCAgEBpwICRm9yw6p0qQ0");
        let spread = format!(" {}\n{} ", &code[..9], &code[9..]);
        let back = Deck::from_code(&spread, &library).expect("the deck");
        assert_eq!((&back.name, &back.hero), (&deck.name, &deck.hero));
        assert_eq!(back.cards, deck.cards);
        assert_eq!(back.version, "1.2.0");
        assert_ne!(back.id, deck.id);

        let empty = Deck::default().code(&library).expect("a code");
        assert_eq!(
            Deck::from_code(&empty, &library).expect("a deck").total(),
            0
        );
    }

    #[test]
    fn a_wrong_code_is_refused() {
        let (library, deck) = (library(), deck());
        let read = |code: &str| Deck::from_code(code, &library).expect_err("a wrong code");
        assert_eq!(read("hello"), CodeError::NotACode);
        assert_eq!(read(""), CodeError::NotACode);
        assert_eq!(read(MARK), CodeError::Broken);
        assert_eq!(read("TC1-é"), CodeError::Broken);
        let code = deck.code(&library).expect("a code");
        for at in MARK.len()..code.len() {
            let other = if code.as_bytes()[at] == b'A' {
                "B"
            } else {
                "A"
            };
            let wrong = format!("{}{other}{}", &code[..at], &code[at + 1..]);
            // The last letter can have bits that no byte uses.
            if let Ok(back) = Deck::from_code(&wrong, &library) {
                assert_eq!((at + 1, &back.cards), (code.len(), &deck.cards));
            }
        }
        let mut bytes = Vec::new();
        [125_u64, 0].into_iter().for_each(|n| put(&mut bytes, n));
        bytes.extend(sum(&bytes));
        let unknown = format!("{MARK}{}", to_letters(&bytes));
        assert_eq!(read(&unknown), CodeError::Unknown);
    }

    #[test]
    fn decks_are_kept_and_a_broken_file_is_put_aside() {
        let folder = std::env::temp_dir().join(format!("companion-decks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let mut shelf = Shelf::<Deck>::load(&folder);
        assert!(shelf.all.is_empty());
        let id = shelf.put(deck());
        shelf.save().expect("saved");
        assert_eq!(Shelf::load(&folder).get(&id), shelf.get(&id));

        fs::write(folder.join("decks.json"), "[{").expect("written");
        assert!(Shelf::<Deck>::load(&folder).all.is_empty());
        let files = fs::read_dir(&folder).expect("the folder").flatten();
        let mut names = files.map(|file| file.file_name().to_string_lossy().into_owned());
        assert!(names.any(|name| name.starts_with("decks-broken-")));
        let _ = fs::remove_dir_all(&folder);
    }
}
