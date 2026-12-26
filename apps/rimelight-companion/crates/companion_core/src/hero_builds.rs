//! The player's Grand Crusade hero builds, and what a hero can pick from. A build is a level and a choice of abilities: four basic
//! abilities with one modifier of each category, an ultimate and a Taler ability.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Language;
use crate::decks::OnShelf;

/// How many basic abilities a build has.
pub const BASICS: usize = 4;

/// A text of the content, by language code.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Text(BTreeMap<String, String>);

impl Text {
    pub fn get(&self, language: Language) -> &str {
        let own = self
            .0
            .iter()
            .find(|(code, _)| Language::from_code(code) == language);
        let text = own.map(|(_, text)| text).or_else(|| self.0.get("en"));
        text.map_or("", String::as_str)
    }

    fn read(value: &Value) -> Self {
        let texts = value.as_object().into_iter().flatten();
        let texts =
            texts.filter_map(|(code, text)| Some((code.clone(), text.as_str()?.to_owned())));
        Self(texts.collect())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Basic,
    Ultimate,
    Taler,
}

/// What changes about a basic ability. One of each is picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Form,
    Function,
    Flavor,
}

impl Category {
    pub const ALL: [Self; 3] = [Self::Form, Self::Function, Self::Flavor];

    /// Its name in the content, which is also how a build keeps the pick.
    pub fn id(self) -> &'static str {
        match self {
            Self::Form => "form",
            Self::Function => "function",
            Self::Flavor => "flavor",
        }
    }

    pub fn label(self, language: Language) -> &'static str {
        match self {
            Self::Form => language.pick("Form", "Forma"),
            Self::Function => language.pick("Function", "Função"),
            Self::Flavor => language.pick("Flavor", "Sabor"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Modifier {
    pub id: String,
    pub category: Category,
    pub name: Text,
    pub description: Text,
    pub retired: bool,
}

#[derive(Clone, Debug)]
pub struct Ability {
    pub id: String,
    pub hero: String,
    pub slot: Slot,
    /// The hero tier that unlocks it.
    pub tier: u32,
    /// The id of its kind.
    pub archetype: String,
    pub name: Text,
    pub description: Text,
    pub modifiers: Vec<Modifier>,
    pub retired: bool,
    order: i64,
}

#[derive(Clone, Debug)]
pub struct Tier {
    pub tier: u32,
    pub level: u32,
    pub title: Text,
}

#[derive(Clone, Debug)]
pub struct Hero {
    pub id: String,
    pub name: Text,
    /// From the first to the last.
    pub tiers: Vec<Tier>,
}

/// A stat that every hero starts with.
#[derive(Clone, Debug)]
pub struct BaseStat {
    pub name: Text,
    pub value: f64,
    /// `number`, `percent`, `seconds`, `meters` or `meters_per_second`.
    pub unit: String,
    order: (i64, i64),
}

/// Everything builds are made of.
#[derive(Clone, Debug, Default)]
pub struct Crusade {
    /// The heroes that have abilities.
    pub heroes: Vec<Hero>,
    /// Every ability, in their order.
    pub abilities: Vec<Ability>,
    pub stats: Vec<BaseStat>,
    archetypes: BTreeMap<String, Text>,
}

impl Crusade {
    /// Reads the values of a public pack, by type and id.
    pub(crate) fn read(types: &BTreeMap<String, BTreeMap<String, Value>>) -> Self {
        let records = |name: &str| types.get(name).into_iter().flatten();
        let number = |value: &Value| value.as_i64().unwrap_or_default();
        let count = |value: &Value| u32::try_from(number(value)).unwrap_or_default();
        let text_of = |value: &Value| value.as_str().unwrap_or_default().to_owned();

        let mut abilities: Vec<Ability> = records("Ability")
            .filter_map(|(id, ability)| {
                let slot = match ability["slot"].as_str()? {
                    "basic" => Slot::Basic,
                    "ultimate" => Slot::Ultimate,
                    "taler" => Slot::Taler,
                    _ => return None,
                };
                let modifiers = ability["modifiers"].as_array().into_iter().flatten();
                let modifiers = modifiers.filter_map(|item| {
                    let value = &item["value"];
                    let value = if value.is_null() { item } else { value };
                    let category = value["category"].as_str()?;
                    Some(Modifier {
                        id: text_of(&item["id"]),
                        category: Category::ALL.into_iter().find(|c| c.id() == category)?,
                        name: Text::read(&value["name"]),
                        description: Text::read(&value["description"]),
                        retired: item["retired"] == true,
                    })
                });
                Some(Ability {
                    id: id.clone(),
                    hero: text_of(&ability["hero"]),
                    slot,
                    tier: count(&ability["tier"]),
                    archetype: text_of(&ability["kind"]),
                    name: Text::read(&ability["display_name"]),
                    description: Text::read(&ability["description"]),
                    modifiers: modifiers.collect(),
                    retired: ability["retired"] == true,
                    order: number(&ability["sort_order"]),
                })
            })
            .collect();
        abilities.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));

        let mut heroes: Vec<Hero> = records("Hero")
            .filter(|(id, hero)| {
                hero["retired"] != true && abilities.iter().any(|a| a.hero == **id)
            })
            .map(|(id, hero)| {
                let tiers = hero["tiers"].as_array().into_iter().flatten();
                let mut tiers: Vec<Tier> = tiers
                    .map(|item| {
                        let value = &item["value"];
                        let value = if value.is_null() { item } else { value };
                        Tier {
                            tier: count(&value["tier"]),
                            level: count(&value["level"]),
                            title: Text::read(&value["title"]),
                        }
                    })
                    .collect();
                tiers.sort_by_key(|t| t.tier);
                Hero {
                    id: id.clone(),
                    name: Text::read(&hero["display_name"]),
                    tiers,
                }
            })
            .collect();
        heroes.sort_by(|a, b| {
            a.name
                .get(Language::English)
                .cmp(b.name.get(Language::English))
        });

        let kind_order = |id: &Value| {
            let kind = id.as_str().and_then(|id| types.get("Kind")?.get(id));
            kind.map_or(0, |kind| number(&kind["sort_order"]))
        };
        let mut stats: Vec<BaseStat> = records("CrusadeStat")
            .filter_map(|(_, stat)| {
                // The pack keeps decimals as whole numbers of their last place, and this one has two places.
                let value = stat["base_value"].as_i64()?;
                Some(BaseStat {
                    name: Text::read(&stat["display_name"]),
                    value: value as f64 / 100.0,
                    unit: text_of(&stat["unit"]),
                    order: (kind_order(&stat["kind"]), number(&stat["sort_order"])),
                })
            })
            .collect();
        stats.sort_by_key(|s| s.order);

        let archetypes = records("Kind")
            .map(|(id, kind)| (id.clone(), Text::read(&kind["display_name"])))
            .collect();
        Self {
            heroes,
            abilities,
            stats,
            archetypes,
        }
    }

    pub fn hero(&self, id: &str) -> Option<&Hero> {
        self.heroes.iter().find(|hero| hero.id == id)
    }

    pub fn ability(&self, id: &str) -> Option<&Ability> {
        self.abilities.iter().find(|ability| ability.id == id)
    }

    pub fn archetype(&self, ability: &Ability, language: Language) -> &str {
        let name = self.archetypes.get(&ability.archetype);
        name.map_or("", |name| name.get(language))
    }

    /// The abilities a hero can put in a slot, with the ones of tiers that aren't reached yet.
    pub fn choices<'a>(&'a self, hero: &'a str, slot: Slot) -> impl Iterator<Item = &'a Ability> {
        let fits = move |a: &&Ability| a.hero == hero && a.slot == slot && !a.retired;
        self.abilities.iter().filter(fits)
    }
}

impl Hero {
    /// The highest tier a hero of this level has.
    pub fn tier_at(&self, level: u32) -> u32 {
        let reached = self.tiers.iter().filter(|t| t.level <= level);
        reached.map(|t| t.tier).max().unwrap_or_default()
    }
}

/// One basic ability of a build.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pick {
    #[serde(default)]
    pub ability: Option<String>,
    /// The id of the modifier of each category, by the category's name.
    #[serde(default)]
    pub modifiers: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeroBuild {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hero: Option<String>,
    #[serde(default)]
    pub level: u32,
    #[serde(default)]
    pub basics: [Pick; BASICS],
    #[serde(default)]
    pub ultimate: Option<String>,
    #[serde(default)]
    pub taler: Option<String>,
}

impl HeroBuild {
    pub fn new(name: &str) -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            id: format!("{:x}", since.unwrap_or_default().as_nanos()),
            name: name.to_owned(),
            level: 100,
            ..Self::default()
        }
    }

    /// What one hero can pick, another can't, so choosing another hero starts the abilities again.
    pub fn set_hero(&mut self, hero: &str) {
        if self.hero.as_deref() != Some(hero) {
            self.hero = Some(hero.to_owned());
            self.basics = Default::default();
            self.ultimate = None;
            self.taler = None;
        }
    }

    /// Puts an ability in a basic slot. One that is in another slot moves here with its modifiers.
    pub fn set_basic(&mut self, slot: usize, ability: &str) {
        let Some(old) = self.basics.get(slot) else {
            return;
        };
        if old.ability.as_deref() == Some(ability) {
            return;
        }
        let from = self
            .basics
            .iter()
            .position(|p| p.ability.as_deref() == Some(ability));
        let pick = from.map(|from| std::mem::take(&mut self.basics[from]));
        self.basics[slot] = pick.unwrap_or_else(|| Pick {
            ability: Some(ability.to_owned()).filter(|a| !a.is_empty()),
            modifiers: BTreeMap::new(),
        });
    }

    pub fn set_modifier(&mut self, slot: usize, category: Category, modifier: &str) {
        if let Some(pick) = self.basics.get_mut(slot) {
            pick.modifiers
                .insert(category.id().to_owned(), modifier.to_owned());
        }
    }

    /// Whether every slot and every modifier is picked, and nothing needs a higher level.
    pub fn finished(&self, crusade: &Crusade) -> bool {
        let Some(hero) = self.hero.as_deref().and_then(|h| crusade.hero(h)) else {
            return false;
        };
        let tier = hero.tier_at(self.level);
        let open = |id: Option<&String>| {
            id.and_then(|id| crusade.ability(id))
                .is_some_and(|a| !a.retired && a.tier <= tier)
        };
        let basics = self
            .basics
            .iter()
            .all(|pick| open(pick.ability.as_ref()) && pick.modifiers.len() == Category::ALL.len());
        basics && open(self.ultimate.as_ref()) && open(self.taler.as_ref())
    }
}

impl OnShelf for HeroBuild {
    const FILE: &'static str = "hero-builds";

    fn id(&self) -> &str {
        &self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ability_moves_with_its_modifiers_instead_of_being_twice() {
        let mut build = HeroBuild::new("Test");
        build.set_basic(0, "bolt");
        build.set_modifier(0, Category::Form, "wide");
        build.set_basic(2, "bolt");
        assert_eq!(build.basics[0], Pick::default());
        assert_eq!(build.basics[2].ability.as_deref(), Some("bolt"));
        assert_eq!(
            build.basics[2].modifiers.get("form").map(String::as_str),
            Some("wide")
        );
    }
}
