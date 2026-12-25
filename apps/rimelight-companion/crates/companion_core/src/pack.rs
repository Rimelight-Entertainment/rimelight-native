//! The game's content: every page of the website's database, in the one file `gtc` compiles for the public. The website and this
//! app show the same pages.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization as _;

use crate::Language;
use crate::decks::{Card, CardKind};

/// The public pack as the server sends it. This app reads format 1, the `PACK_FORMAT` of `game_content`.
#[derive(Deserialize)]
struct File {
    wiki: BTreeMap<String, Vec<List>>,
    /// The values of every record, by its type and id.
    #[serde(default)]
    types: BTreeMap<String, BTreeMap<String, Value>>,
}

/// One type of thing in the game, such as the items, with its pages in order.
#[derive(Clone, Debug, Deserialize)]
pub struct List {
    /// The type's name in the content, such as `Item`. It doesn't change with the language.
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    pub plural: String,
    /// The first part of its pages' addresses, such as `items`.
    pub address: String,
    pub pages: Vec<Page>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Page {
    pub id: String,
    pub name: String,
    /// `items/copper-ore`.
    pub address: String,
    #[serde(default)]
    pub intro: Vec<String>,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub blocks: Vec<Value>,
    /// The hash of its picture.
    pub image: Option<String>,
    #[serde(default)]
    pub retired: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Section {
    pub name: String,
    /// A label and what it says.
    pub facts: Vec<(String, Vec<Word>)>,
}

/// A piece of a fact.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Word {
    Text(String),
    /// The name of another record, with its page if it has one.
    Name {
        text: String,
        to: Option<String>,
    },
    /// The part that isn't shown, such as the chance of a drop nobody has found.
    Other {
        other: String,
    },
}

/// A piece of a page's written text. The words are Markdown, with links to the addresses of other pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading { text: String, depth: usize },
    Text(String),
    Item { text: String, depth: usize },
    Quote(String),
    Code(String),
    Divider,
}

/// What a search found.
#[derive(Clone, Copy, Debug)]
pub struct Hit<'a> {
    pub list: &'a List,
    pub page: &'a Page,
}

/// A page with what search looks through.
struct Entry {
    list: usize,
    page: usize,
    name: String,
    words: String,
}

/// The content in one language.
struct Tongue {
    lists: Vec<List>,
    by_address: HashMap<String, (usize, usize)>,
    /// Every page, by the id of what it is about.
    by_id: HashMap<String, (usize, usize)>,
    entries: Vec<Entry>,
}

/// A release of the game's content, ready to read and search.
pub struct Library {
    pub version: String,
    tongues: BTreeMap<String, Tongue>,
    cards: BTreeMap<String, Card>,
}

impl Library {
    /// Reads a public pack. The error is for the log.
    pub fn read(bytes: &[u8], version: &str) -> Result<Self, String> {
        let file: File = serde_json::from_slice(bytes).map_err(|e| format!("the pack: {e}"))?;
        if !file.wiki.contains_key("en") {
            return Err("the pack has no English pages".to_owned());
        }
        let cards = file.types.get("Card").into_iter().flatten();
        let cards = cards.filter_map(|(id, card)| Some((id.clone(), read_card(id, card)?)));
        let cards = cards.collect();
        let tongues = file.wiki.into_iter();
        Ok(Self {
            version: version.to_owned(),
            tongues: tongues.map(|(l, lists)| (l, Tongue::new(lists))).collect(),
            cards,
        })
    }

    fn tongue(&self, language: Language) -> &Tongue {
        self.tongues
            .iter()
            .find(|(code, _)| Language::from_code(code) == language)
            .map_or_else(|| &self.tongues["en"], |(_, tongue)| tongue)
    }

    pub fn lists(&self, language: Language) -> &[List] {
        &self.tongue(language).lists
    }

    /// The list at `items`.
    pub fn list(&self, language: Language, address: &str) -> Option<&List> {
        self.lists(language).iter().find(|l| l.address == address)
    }

    /// The page at `items/copper-ore`, with its list.
    pub fn page(&self, language: Language, address: &str) -> Option<Hit<'_>> {
        let tongue = self.tongue(language);
        let (list, page) = *tongue.by_address.get(address)?;
        Some(tongue.hit(list, page))
    }

    /// The cards of Tale C, with the retired ones.
    pub fn cards(&self) -> impl Iterator<Item = &Card> {
        self.cards.values()
    }

    pub fn card(&self, id: &str) -> Option<&Card> {
        self.cards.get(id)
    }

    pub fn card_by_code(&self, code: u64) -> Option<&Card> {
        self.cards().find(|card| card.code == Some(code))
    }

    /// The page of the thing with this id.
    pub fn page_of(&self, language: Language, id: &str) -> Option<Hit<'_>> {
        let tongue = self.tongue(language);
        let (list, page) = *tongue.by_id.get(id)?;
        Some(tongue.hit(list, page))
    }

    /// The name of the thing with this id.
    pub fn name(&self, language: Language, id: &str) -> Option<&str> {
        Some(&self.page_of(language, id)?.page.name)
    }

    /// What has this name. Accents and capitals don't matter.
    pub fn named(&self, language: Language, name: &str) -> Vec<Hit<'_>> {
        let (tongue, name) = (self.tongue(language), fold(name));
        let found = tongue.entries.iter().filter(|entry| entry.name == name);
        found
            .map(|entry| tongue.hit(entry.list, entry.page))
            .collect()
    }

    /// The pages where every word of `query` is found, the best ones first: the name starts with it, a word of the name does, it is
    /// in the name, it is in the text. Accents and capitals don't matter.
    pub fn search(&self, language: Language, query: &str, most: usize) -> Vec<Hit<'_>> {
        let query = fold(query);
        let query = query.trim();
        if query.is_empty() {
            return Vec::new();
        }
        let tongue = self.tongue(language);
        let mut found: Vec<(u8, &Entry)> = tongue
            .entries
            .iter()
            .filter_map(|entry| Some((entry.rank(query)?, entry)))
            .collect();
        found.sort_by(|(a, x), (b, y)| (a, &x.name).cmp(&(b, &y.name)));
        found
            .into_iter()
            .take(most)
            .map(|(_, entry)| tongue.hit(entry.list, entry.page))
            .collect()
    }
}

impl Tongue {
    fn new(lists: Vec<List>) -> Self {
        let mut by_address = HashMap::new();
        let mut by_id = HashMap::new();
        let mut entries = Vec::new();
        for (l, list) in lists.iter().enumerate() {
            for (p, page) in list.pages.iter().enumerate() {
                by_address.insert(page.address.clone(), (l, p));
                by_id.insert(page.id.clone(), (l, p));
                let mut words = vec![list.label.clone()];
                words.extend(page.intro.iter().cloned());
                for (label, value) in page.facts() {
                    words.push(label.to_owned());
                    words.push(plain(value));
                }
                for block in page.blocks() {
                    words.extend(block.words().map(str::to_owned));
                }
                entries.push(Entry {
                    list: l,
                    page: p,
                    name: fold(&page.name),
                    words: fold(&words.join(" ")),
                });
            }
        }
        Self {
            lists,
            by_address,
            by_id,
            entries,
        }
    }

    fn hit(&self, list: usize, page: usize) -> Hit<'_> {
        let list = &self.lists[list];
        Hit {
            list,
            page: &list.pages[page],
        }
    }
}

impl Entry {
    /// How well the entry fits, 0 is best. None when a word of the query isn't in it.
    fn rank(&self, query: &str) -> Option<u8> {
        if self.name.starts_with(query) {
            return Some(0);
        }
        let starts = |word: &str| self.name.split_whitespace().any(|n| n.starts_with(word));
        let every = |fits: &dyn Fn(&str) -> bool| query.split_whitespace().all(fits);
        if every(&starts) {
            Some(1)
        } else if every(&|word| self.name.contains(word)) {
            Some(2)
        } else {
            every(&|word| self.name.contains(word) || self.words.contains(word)).then_some(3)
        }
    }
}

impl List {
    /// The labels of the facts worth a column beside the name: short ones that at least half of the pages have and that aren't
    /// the same everywhere. At most `most`.
    pub fn columns(&self, most: usize) -> Vec<String> {
        let mut found: Vec<(String, Vec<String>)> = Vec::new();
        for page in &self.pages {
            for (label, words) in page.facts() {
                let text = plain(words);
                match found.iter_mut().find(|(l, _)| l == label) {
                    Some((_, values)) => values.push(text),
                    None => found.push((label.to_owned(), vec![text])),
                }
            }
        }
        found.retain(|(_, values)| {
            let short = values.iter().all(|v| v.chars().count() <= 28);
            let differs = self.pages.len() == 1 || values.iter().any(|v| *v != values[0]);
            short && differs && values.len() * 2 >= self.pages.len()
        });
        found.into_iter().map(|(l, _)| l).take(most).collect()
    }
}

impl Page {
    pub fn facts(&self) -> impl Iterator<Item = (&str, &[Word])> {
        let facts = self.sections.iter().flat_map(|s| &s.facts);
        facts.map(|(label, words)| (label.as_str(), words.as_slice()))
    }

    /// The words of the first fact with this label.
    pub fn fact(&self, label: &str) -> Option<String> {
        self.facts()
            .find(|(l, _)| *l == label)
            .map(|(_, words)| plain(words))
    }

    /// Its written text.
    pub fn blocks(&self) -> Vec<Block> {
        let mut out = Vec::new();
        self.blocks.iter().for_each(|b| read_block(b, 0, &mut out));
        out
    }
}

impl Block {
    fn words(&self) -> Option<&str> {
        match self {
            Self::Heading { text, .. } | Self::Item { text, .. } => Some(text),
            Self::Text(text) | Self::Quote(text) | Self::Code(text) => Some(text),
            Self::Divider => None,
        }
    }
}

/// The rules of a card. None when it is of a kind this app doesn't know.
fn read_card(id: &str, card: &Value) -> Option<Card> {
    let rules = &card["rules"];
    Some(Card {
        id: id.to_owned(),
        code: card["code"].as_u64(),
        kind: CardKind::from_id(rules["case"].as_str()?)?,
        cost: rules["mana_cost"]
            .as_u64()
            .and_then(|cost| cost.try_into().ok()),
        retired: card["retired"] == true,
    })
}

/// The words of a fact as text.
pub fn plain(words: &[Word]) -> String {
    let text = |word: &Word| match word {
        Word::Text(text) | Word::Name { text, .. } => text.clone(),
        Word::Other { other } => other.clone(),
    };
    words.iter().map(text).collect()
}

/// The words of a fact as Markdown, with links to the pages of the records it names.
pub fn markdown(words: &[Word]) -> String {
    let text = |word: &Word| match word {
        Word::Name { text, to: Some(to) } => link(text, to),
        Word::Text(text) | Word::Name { text, .. } => escape(text),
        Word::Other { other } => escape(other),
    };
    words.iter().map(text).collect()
}

pub fn link(text: &str, to: &str) -> String {
    format!("[{}](<{}>)", escape(text), to.replace(['<', '>'], ""))
}

/// Text that Markdown shows as it is. A line break stays one.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out.push_str("\\\n"),
            c if c.is_ascii_punctuation() => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
    out
}

/// Reads one block of a written page. A kind this app doesn't draw shows its words and what is inside it.
fn read_block(block: &Value, depth: usize, out: &mut Vec<Block>) {
    let props = &block["props"];
    let rich = |name: &str| Some(inline(&props[name])).filter(|t| !t.trim().is_empty());
    let kind = block["type"].as_str().unwrap_or_default();
    let mut inside = depth;
    match kind {
        "DividerBlock" => out.push(Block::Divider),
        "CodeBlock" => {
            let code = props["code"].as_str().unwrap_or_default();
            out.push(Block::Code(code.to_owned()));
        }
        "QuoteBlock" => out.extend(rich("text").map(Block::Quote)),
        "ListItemBlock" => {
            out.extend(rich("content").map(|text| Block::Item { text, depth }));
            inside += 1;
        }
        "TableBlock" => {
            let columns = props["columns"].as_array().into_iter().flatten();
            let columns: Vec<_> = columns.filter_map(|c| c["key"].as_str()).collect();
            for row in props["rows"].as_array().into_iter().flatten() {
                let cells = columns.iter().map(|key| inline(&row[*key]));
                out.push(Block::Text(cells.collect::<Vec<_>>().join(" · ")));
            }
        }
        _ => {
            if let Some(text) = rich("title").or_else(|| rich("label")) {
                out.push(Block::Heading { text, depth });
                inside += 1;
            }
            for name in ["text", "line", "description", "caption"] {
                out.extend(rich(name).map(Block::Text));
            }
        }
    }
    for child in block["children"].as_array().into_iter().flatten() {
        read_block(child, inside, out);
    }
}

/// A written text as Markdown: plain, or pieces of text, links and names of records.
fn inline(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return escape(text);
    }
    let mut out = String::new();
    for node in value.as_array().into_iter().flatten() {
        let text = node["text"].as_str().unwrap_or_default();
        if let Some(to) = node["to"].as_str() {
            out.push_str(&link(text, to));
            continue;
        }
        if node["type"] == "link" {
            let shown = match node["children"].as_array() {
                Some(_) => inline(&node["children"]),
                None => escape(text),
            };
            out.push_str(&shown);
            continue;
        }
        let has = |mark: &str| {
            let marks = node["marks"].as_array().into_iter().flatten();
            marks.filter_map(Value::as_str).any(|m| m == mark)
        };
        // Markdown needs the marks against the words, so the spaces go outside.
        let inner = text.trim();
        let mark = match (has("bold"), has("italic")) {
            _ if inner.is_empty() => "",
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            (false, false) => "",
        };
        let start = text.len() - text.trim_start().len();
        let end = start + inner.len();
        out.push_str(&escape(&text[..start]));
        out.push_str(&format!("{mark}{}{mark}", escape(inner)));
        out.push_str(&escape(text.get(end..).unwrap_or_default()));
    }
    out
}

/// A text without accents and capitals.
pub fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    /// Invented content: no names or numbers of the game are in this repository.
    pub(crate) fn pack() -> Vec<u8> {
        let item = |id: &str, name: &str, price: &str, more: Value| {
            let mut page = json!({
                "id": id, "name": name, "address": format!("items/{id}"), "intro": ["A thing to test with."],
                "sections": [{ "name": "", "facts": [["Price", [price, " gold"]], ["Kind", [{ "text": "Fruit" }]]] }],
            });
            let page_map = page.as_object_mut().expect("an object");
            page_map.extend(more.as_object().cloned().unwrap_or_default());
            page
        };
        let english = json!([
            { "type": "Item", "label": "Item", "plural": "Items", "address": "items", "pages": [
                item("apple", "Red Apple", "12", json!({
                    "sections": [{ "name": "Shop", "facts": [
                        ["Price", ["12", " gold"]],
                        ["Kind", [{ "text": "Fruit" }]],
                        ["Used in", [{ "text": "Pie_1", "to": "recipes/pie" }, " and more"]],
                    ] }],
                    "blocks": [
                        { "id": "a", "type": "SectionBlock", "props": { "title": [{ "type": "text", "text": "Taste" }] }, "children": [
                            { "id": "b", "type": "ParagraphBlock", "props": { "text": [
                                { "type": "text", "text": "Goes in a " },
                                { "type": "mention", "text": "Pie", "to": "recipes/pie" },
                                { "type": "text", "text": " very well", "marks": ["bold"] },
                            ] } },
                        ] },
                        { "id": "c", "type": "DividerBlock", "props": {} },
                    ],
                })),
                item("pear", "Énea Pear", "9", json!({})),
            ] },
            { "type": "Recipe", "label": "Recipe", "plural": "Recipes", "address": "recipes", "pages": [
                { "id": "pie", "name": "Pie", "address": "recipes/pie", "intro": ["Needs an apple."], "sections": [] },
            ] },
            { "type": "Card", "label": "Card", "plural": "Cards", "address": "cards", "pages": [
                { "id": "ace", "name": "Ace", "address": "cards/ace", "sections": [] },
            ] },
        ]);
        let mut portuguese = english.clone();
        portuguese[0]["plural"] = json!("Itens");
        portuguese[0]["pages"][0]["name"] = json!("Maçã");
        json!({ "format": 1, "pack": "public", "types": {}, "wiki": { "en": english, "pt-BR": portuguese } })
            .to_string()
            .into_bytes()
    }

    pub(crate) fn library() -> Library {
        Library::read(&pack(), "1.2.0").expect("the pack")
    }

    fn names(hits: &[Hit<'_>]) -> Vec<String> {
        hits.iter().map(|h| h.page.name.clone()).collect()
    }

    #[test]
    fn a_page_is_found_by_its_address_in_the_players_language() {
        let library = library();
        let english = library
            .page(Language::English, "items/apple")
            .expect("a page");
        assert_eq!(
            (&*english.page.name, &*english.list.plural),
            ("Red Apple", "Items")
        );
        let portuguese = library
            .page(Language::Portuguese, "items/apple")
            .expect("a page");
        assert_eq!(portuguese.page.name, "Maçã");
        assert!(library.page(Language::English, "items/none").is_none());
    }

    #[test]
    fn a_pack_without_pages_is_refused() {
        assert!(Library::read(br#"{"types":{}}"#, "1").is_err());
        assert!(Library::read(br#"{"wiki":{}}"#, "1").is_err());
    }

    #[test]
    fn search_ranks_names_first_and_forgives_accents() {
        let library = library();
        let find = |q: &str| names(&library.search(Language::English, q, 10));
        // The name of one, the text of the other.
        assert_eq!(find("apple"), ["Red Apple", "Pie"]);
        assert_eq!(find("enea"), ["Énea Pear"]);
        assert_eq!(find("PEAR énea"), ["Énea Pear"]);
        assert_eq!(find("gold fruit"), ["Énea Pear", "Red Apple"]);
        assert!(find("  ").is_empty() && find("apple zzz").is_empty());
        assert_eq!(library.search(Language::English, "a", 1).len(), 1);
        assert_eq!(
            names(&library.search(Language::Portuguese, "maca", 9)),
            ["Maçã"]
        );
    }

    #[test]
    fn a_list_has_columns_for_what_differs() {
        let library = library();
        let items = library.list(Language::English, "items").expect("a list");
        // The kind is the same for both. Only one has "Used in", which is half.
        assert_eq!(items.columns(1), ["Price"]);
        assert_eq!(items.pages[1].fact("Price").as_deref(), Some("9 gold"));
    }

    #[test]
    fn words_become_markdown_with_links() {
        let library = library();
        let apple = library
            .page(Language::English, "items/apple")
            .expect("a page")
            .page;
        let (_, used) = apple.facts().nth(2).expect("a fact");
        assert_eq!(plain(used), "Pie_1 and more");
        assert_eq!(markdown(used), r"[Pie\_1](<recipes/pie>) and more");
        assert_eq!(
            apple.blocks(),
            [
                Block::Heading {
                    text: "Taste".into(),
                    depth: 0
                },
                Block::Text("Goes in a [Pie](<recipes/pie>) **very well**".into()),
                Block::Divider,
            ]
        );
    }
}
