//! The guides a player writes. One is written as plain text in which a few marks at the start of a line make something else of it:
//!
//! - `# Words` is a heading, `- words` and `1. words` are lists.
//! - `![words](picture)` is a picture. It is named by the hash of its bytes, and it is kept in the app's folder.
//! - A line with only a YouTube link is a video, and one with only the link of a shared deck is that deck. Words after a video's
//!   link are its caption.
//! - In a text, `**words**` is bold, `*words*` is italic, and `[[Name]]` is something of the game.
//!
//! What is kept has the id in place of a name, so a guide always shows the current one. The website gets the text as blocks.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::Language;
use crate::decks::OnShelf;
use crate::notes::Notes;
use crate::online::{Build, address_in};
use crate::pack::{Library, escape, link};

/// The limits of the website (player-builds-logic.ts).
pub const NAME_MOST: usize = 60;
pub const SUMMARY_MOST: usize = 200;
const TEXT_MOST: usize = 40_000;
const BLOCKS_MOST: usize = 300;
const PICTURES_MOST: usize = 30;

/// How much of a picture's name the writer sees.
const SHORT: usize = 10;

pub const TOPICS: [&str; 8] = [
    "beginner",
    "upgrades",
    "gathering",
    "dungeons",
    "bosses",
    "gold",
    "decks",
    "other",
];

pub fn topic_label(topic: &str, language: Language) -> &str {
    match topic {
        "beginner" => language.pick("Beginners", "Iniciantes"),
        "upgrades" => language.pick("Upgrades", "Melhorias"),
        "gathering" => language.pick("Gathering", "Coleta"),
        "dungeons" => language.pick("Dungeons", "Masmorras"),
        "bosses" => language.pick("Bosses", "Chefes"),
        "gold" => language.pick("Gold", "Ouro"),
        "decks" => language.pick("Decks", "Baralhos"),
        "other" => language.pick("Something else", "Outra coisa"),
        other => other,
    }
}

/// A piece of a guide, as the website keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Block {
    Heading {
        text: String,
    },
    Text {
        text: String,
    },
    List {
        numbered: bool,
        items: Vec<String>,
    },
    Picture {
        picture: String,
        text: String,
    },
    /// The id of a YouTube video.
    Video {
        video: String,
        text: String,
    },
    /// The address of a shared deck.
    Deck {
        address: String,
    },
}

/// What a guide was when it was last sent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub name: String,
    pub summary: String,
    pub topic: String,
    pub text: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub address: String,
    /// `everyone`, `link` or `me`.
    pub visibility: String,
    pub sent: Snapshot,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guide {
    pub id: String,
    /// The Tale it is about, as in an address.
    pub tale: String,
    pub name: String,
    pub summary: String,
    /// One of `TOPICS`, or empty.
    pub topic: String,
    pub text: String,
    /// The version of the game it was last checked against.
    pub version: String,
    #[serde(default)]
    pub shared: Option<Shared>,
}

impl OnShelf for Guide {
    const FILE: &'static str = "guides";

    fn id(&self) -> &str {
        &self.id
    }
}

/// What a guide needs before it can be shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    Name,
    Summary,
    Topic,
    Text,
    /// Every mention is something of the game.
    Mentions,
    /// It is within the limits.
    Size,
}

impl Guide {
    pub fn new(tale: &str, version: &str) -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            id: format!("{:x}", since.unwrap_or_default().as_nanos()),
            tale: tale.to_owned(),
            version: version.to_owned(),
            ..Self::default()
        }
    }

    /// A shared guide of the player's own, as one on this computer.
    pub fn from_build(build: &Build) -> Self {
        let guide = Self {
            name: build.name.clone(),
            summary: build.summary.clone().unwrap_or_default(),
            topic: build.tags.first().cloned().unwrap_or_default(),
            text: text_of(build.blocks.as_deref().unwrap_or_default()),
            ..Self::new(build.tale.as_deref().unwrap_or_default(), &build.version)
        };
        let shared = Shared {
            address: build.address.clone(),
            visibility: build.visibility.clone(),
            sent: guide.snapshot(),
        };
        Self {
            shared: Some(shared),
            ..guide
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            name: self.name.clone(),
            summary: self.summary.clone(),
            topic: self.topic.clone(),
            text: self.text.clone(),
            version: self.version.clone(),
        }
    }

    /// What it needs, and whether it has it.
    pub fn needs(&self, library: &Library) -> Vec<(Need, bool)> {
        let blocks = blocks(&self.text);
        let written = |text: &str, most| (1..=most).contains(&text.trim().chars().count());
        let pictures = blocks.iter().filter(|b| matches!(b, Block::Picture { .. }));
        let fits = blocks.len() <= BLOCKS_MOST
            && self.text.chars().count() <= TEXT_MOST
            && pictures.count() <= PICTURES_MOST;
        let mut needs = vec![
            (Need::Name, written(&self.name, NAME_MOST)),
            (Need::Summary, written(&self.summary, SUMMARY_MOST)),
            (Need::Topic, !self.topic.is_empty()),
            (Need::Text, !blocks.is_empty()),
        ];
        if self.text.contains("[[") {
            let known =
                mentions(&self.text).all(|id| library.page_of(Language::English, id).is_some());
            needs.push((Need::Mentions, known));
        }
        if !fits {
            needs.push((Need::Size, false));
        }
        needs
    }
}

/// The words between each `[[` and `]]`.
fn mentions(text: &str) -> impl Iterator<Item = &str> {
    let parts = text.split("[[").skip(1);
    parts.filter_map(|part| Some(part.split_once("]]")?.0))
}

/// The ids of what a guide mentions.
pub fn mentioned(blocks: &[Block]) -> Vec<&str> {
    let texts = blocks.iter().flat_map(|block| match block {
        Block::Heading { text } | Block::Text { text } => std::slice::from_ref(text),
        Block::Picture { text, .. } | Block::Video { text, .. } => std::slice::from_ref(text),
        Block::List { items, .. } => items.as_slice(),
        Block::Deck { .. } => &[],
    });
    texts.flat_map(|text| mentions(text)).collect()
}

/// Whether a release after `version` changed something the guide mentions. `notes` are newest first.
pub fn is_old(blocks: &[Block], version: &str, notes: &[Notes]) -> bool {
    let ids = mentioned(blocks);
    let newer = notes.iter().take_while(|n| n.release.version != version);
    newer.filter(|n| !n.release.first).any(|n| {
        let changes = n.changes(Language::English);
        changes.iter().any(|change| ids.contains(&change.id))
    })
}

/// Changes each `[[…]]`. One that `f` doesn't know stays as it is.
fn map_mentions(text: &str, f: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("[[") {
        out.push_str(before);
        out.push_str("[[");
        rest = after;
        if let Some((inside, after)) = rest.split_once("]]")
            && let Some(new) = f(inside)
        {
            out.push_str(&new);
            out.push_str("]]");
            rest = after;
        }
    }
    out + rest
}

/// How a mention is written: the name, and the list it is in when something else has that name too.
pub fn mention(library: &Library, language: Language, id: &str) -> Option<String> {
    let hit = library.page_of(language, id)?;
    let same = library.named(language, &hit.page.name).len();
    Some(match same {
        1 => hit.page.name.clone(),
        _ => format!("{}|{}", hit.page.name, hit.list.address),
    })
}

/// The kept text as the writer sees it, with names.
pub fn to_writer(text: &str, library: &Library, language: Language) -> String {
    let named = map_mentions(text, |id| mention(library, language, id));
    map_pictures(&named, |hash| hash.chars().take(SHORT).collect())
}

/// The line that puts a picture in a guide.
pub fn picture_line(hash: &str) -> String {
    let short: String = hash.chars().take(SHORT).collect();
    format!("![]({short})")
}

/// What the writer typed as it is kept, with ids. `pictures` are the names of the pictures on this computer.
pub fn from_writer(
    typed: &str,
    library: &Library,
    language: Language,
    pictures: &[String],
) -> String {
    let find = |words: &str| {
        let (name, list) = match words.split_once('|') {
            Some((name, list)) => (name, Some(list.trim())),
            None => (words, None),
        };
        let mut hits = library.named(language, name.trim());
        hits.retain(|hit| list.is_none_or(|list| hit.list.address == list));
        // Two things with one name: the writer has to say which.
        (hits.len() == 1).then(|| hits[0].page.id.clone())
    };
    let kept = map_mentions(typed, find);
    map_pictures(&kept, |short| {
        let whole = pictures
            .iter()
            .find(|p| !short.is_empty() && p.starts_with(short));
        whole.map_or_else(|| short.to_owned(), Clone::clone)
    })
}

/// A line that is a picture: its words and its name.
fn picture_in(line: &str) -> Option<(&str, &str)> {
    let inside = line.trim().strip_prefix("![")?.strip_suffix(')')?;
    inside.rsplit_once("](")
}

fn map_pictures(text: &str, f: impl Fn(&str) -> String) -> String {
    let line = |line: &str| match picture_in(line) {
        Some((words, name)) => format!("![{words}]({})", f(name)),
        None => line.to_owned(),
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

fn is_hash(text: &str) -> bool {
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    text.len() == 64 && text.bytes().all(hex)
}

/// The id of the YouTube video that a link leads to.
pub fn video_in(link: &str) -> Option<&str> {
    let rest = link.strip_prefix("https://")?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = rest.strip_prefix("m.").unwrap_or(rest);
    let id = if let Some(id) = rest.strip_prefix("youtu.be/") {
        id
    } else {
        let rest = rest.strip_prefix("youtube.com/")?;
        let query = |rest: &'_ str| rest.find("v=").map(|at| at + 2);
        match rest.strip_prefix("shorts/") {
            Some(id) => id,
            None => rest
                .strip_prefix("watch?")
                .and_then(|q| q.get(query(q)?..))?,
        }
    };
    let end = id.find(['?', '&', '#', '/']).unwrap_or(id.len());
    let id = &id[..end];
    let fits = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    (id.len() == 11 && id.chars().all(fits)).then_some(id)
}

/// `- words` or `1. words`: whether it is numbered, and the words.
fn item_in(line: &str) -> Option<(bool, &str)> {
    if let Some(words) = line.strip_prefix("- ") {
        return Some((false, words.trim()));
    }
    let (number, words) = line.split_once(". ")?;
    let numbered = (1..=3).contains(&number.len()) && number.bytes().all(|b| b.is_ascii_digit());
    numbered.then(|| (true, words.trim()))
}

/// The kept text as blocks.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    // Whether the line before belongs to the same text or list.
    let mut joined = false;
    for line in text.lines().map(str::trim) {
        let was_joined = std::mem::replace(&mut joined, false);
        if line.is_empty() {
            continue;
        }
        if let Some(words) = line.strip_prefix('#') {
            let text = words.trim_start_matches('#').trim().to_owned();
            if !text.is_empty() {
                out.push(Block::Heading { text });
            }
            continue;
        }
        if let Some((words, picture)) = picture_in(line).filter(|(_, name)| is_hash(name)) {
            out.push(Block::Picture {
                picture: picture.to_owned(),
                text: words.trim().to_owned(),
            });
            continue;
        }
        let (first, words) = line.split_once(' ').unwrap_or((line, ""));
        if let Some(video) = video_in(first) {
            out.push(Block::Video {
                video: video.to_owned(),
                text: words.trim().to_owned(),
            });
            continue;
        }
        if let Some(address) = address_in(line).filter(|_| line.contains("/b/")) {
            out.push(Block::Deck {
                address: address.to_owned(),
            });
            continue;
        }
        joined = true;
        match (item_in(line), out.last_mut()) {
            (Some((_, "")), _) => {}
            (Some((is, words)), Some(Block::List { numbered, items }))
                if was_joined && *numbered == is =>
            {
                items.push(words.to_owned());
            }
            (Some((numbered, words)), _) => out.push(Block::List {
                numbered,
                items: vec![words.to_owned()],
            }),
            (None, Some(Block::Text { text })) if was_joined => {
                text.push('\n');
                text.push_str(line);
            }
            (None, _) => out.push(Block::Text {
                text: line.to_owned(),
            }),
        }
    }
    out
}

/// Blocks as the text they are written as.
fn text_of(blocks: &[Block]) -> String {
    let text = |block: &Block| match block {
        Block::Heading { text } => format!("# {text}"),
        Block::Text { text } => text.clone(),
        Block::List { numbered, items } => {
            let items = items.iter().enumerate().map(|(n, item)| match numbered {
                true => format!("{}. {item}", n + 1),
                false => format!("- {item}"),
            });
            items.collect::<Vec<_>>().join("\n")
        }
        Block::Picture { picture, text } => format!("![{text}]({picture})"),
        Block::Video { video, text } => format!("https://youtu.be/{video} {text}")
            .trim_end()
            .to_owned(),
        Block::Deck { address } => format!("https://rimelight.com/b/{address}"),
    };
    blocks.iter().map(text).collect::<Vec<_>>().join("\n\n")
}

/// The words of a block as Markdown, with links to the pages of what they mention.
pub fn markdown(text: &str, library: &Library, language: Language) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['*', '[']) {
        out.push_str(&escape(&rest[..at]));
        rest = &rest[at..];
        if let Some(inside) = rest.strip_prefix("[[")
            && let Some((id, after)) = inside.split_once("]]")
        {
            match library.page_of(language, id) {
                Some(hit) => out.push_str(&link(&hit.page.name, &hit.page.address)),
                None => out.push_str(&escape(id)),
            }
            rest = after;
            continue;
        }
        let mark = ["**", "*"].into_iter().find(|mark| rest.starts_with(mark));
        let marked = mark.and_then(|mark| {
            let (inside, after) = rest[mark.len()..].split_once(mark)?;
            // Markdown needs the marks against the words.
            let fits = !inside.is_empty() && inside == inside.trim() && !inside.contains('\n');
            fits.then_some((mark, inside, after))
        });
        if let Some((mark, inside, after)) = marked {
            out.push_str(&format!(
                "{mark}{}{mark}",
                markdown(inside, library, language)
            ));
            rest = after;
        } else {
            let end = mark.map_or(1, str::len);
            out.push_str(&escape(&rest[..end]));
            rest = &rest[end..];
        }
    }
    out + &escape(rest)
}

/// The text after a button of the writer, and what is selected in it then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub text: String,
    pub from: usize,
    pub to: usize,
}

/// Does what a button of the writer says to the selection `from..to`, in bytes. `words` is what goes in for the ones that add
/// something: a name for `mention`, and a whole line for the others.
pub fn place(text: &str, from: usize, to: usize, tool: &str, words: &str) -> Placed {
    let at = |at: usize| text.floor_char_boundary(at.min(text.len()));
    let (from, to) = (at(from.min(to)), at(from.max(to)));
    let (before, chosen, after) = (&text[..from], &text[from..to], &text[to..]);
    let line = before.rfind('\n').map_or(0, |at| at + 1);
    let placed = |parts: [&str; 3], from: usize, to: usize| Placed {
        text: parts.concat(),
        from,
        to,
    };
    match tool {
        "bold" | "italic" => {
            let mark = if tool == "bold" { "**" } else { "*" };
            let marked = format!("{mark}{chosen}{mark}");
            let start = from + mark.len();
            placed([before, &marked, after], start, start + chosen.len())
        }
        "heading" | "list" => {
            let mark = if tool == "heading" { "# " } else { "- " };
            let stop = to + after.find('\n').unwrap_or(after.len());
            let lines = text[line..stop].split('\n');
            let marked = lines.map(|line| match line.strip_prefix(mark) {
                Some(bare) => bare.to_owned(),
                None => format!("{mark}{line}"),
            });
            let marked = marked.collect::<Vec<_>>().join("\n");
            let end = line + marked.len();
            placed([&text[..line], &marked, &text[stop..]], end, end)
        }
        "mention" => {
            let words = format!("[[{words}]]");
            let end = from + words.len();
            placed([before, &words, after], end, end)
        }
        // A line of its own after the one the caret is in.
        _ => {
            let end = to + after.find('\n').unwrap_or(after.len());
            let (before, after) = (text[..end].trim_end(), text[end..].trim_start());
            let gap = if before.is_empty() { "" } else { "\n\n" };
            let words = format!("{gap}{words}\n\n");
            let end = before.len() + words.len();
            placed([before, &words, after], end, end)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::tests::library;

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn a_text_becomes_blocks_and_back() {
        let text = format!(
            "# Where the ore is\n\nMost **[[i1]]** is north.\nGo up.\n\n- By the bridge\n- On the ridge\n1. First\n\n![The map]({HASH})\n\nhttps://www.youtube.com/watch?t=4&v=abcdefghi_- The route\nhttps://rimelight.com/en/b/bcdf2345\n#\n![x](nothing)"
        );
        let text_block = |text: &str| Block::Text {
            text: text.to_owned(),
        };
        let list = |numbered, items: &[&str]| Block::List {
            numbered,
            items: items.iter().map(|item| (*item).to_owned()).collect(),
        };
        let found = blocks(&text);
        assert_eq!(
            found,
            [
                Block::Heading {
                    text: "Where the ore is".to_owned()
                },
                text_block("Most **[[i1]]** is north.\nGo up."),
                list(false, &["By the bridge", "On the ridge"]),
                list(true, &["First"]),
                Block::Picture {
                    picture: HASH.to_owned(),
                    text: "The map".to_owned()
                },
                Block::Video {
                    video: "abcdefghi_-".to_owned(),
                    text: "The route".to_owned()
                },
                Block::Deck {
                    address: "bcdf2345".to_owned()
                },
                text_block("![x](nothing)"),
            ]
        );
        assert_eq!(blocks(&text_of(&found)), found);
        assert_eq!(mentioned(&found), ["i1"]);
        let sent = serde_json::to_value(&found[2]).expect("json");
        assert_eq!(sent["type"], "list");
        assert_eq!(
            video_in("https://youtu.be/abcdefghi_-?t=3"),
            Some("abcdefghi_-")
        );
        assert_eq!(video_in("https://evil.example/youtu.be/abcdefghi_-"), None);
    }

    #[test]
    fn the_writer_sees_names_and_the_ids_are_kept() {
        let library = library();
        let hit = library
            .page(Language::English, "items/apple")
            .expect("a page");
        let id = hit.page.id.clone();
        let kept = format!("Eat [[{id}]] and [[what]] and [[.\n![A]({HASH})");
        let shown = to_writer(&kept, &library, Language::English);
        assert_eq!(
            shown,
            "Eat [[Red Apple]] and [[what]] and [[.\n![A](0123456789)"
        );
        let pictures = [HASH.to_owned()];
        let back = |typed: &str| from_writer(typed, &library, Language::English, &pictures);
        assert_eq!(back(&shown), kept);
        assert_eq!(
            back("[[red apple|items]] [[red apple|cards]]"),
            format!("[[{id}]] [[red apple|cards]]")
        );

        let markdown = |text: &str| markdown(text, &library, Language::English);
        assert_eq!(
            markdown(&format!("**Eat [[{id}]]**, 2*3 * [x]")),
            "**Eat [Red Apple](<items/apple>)**\\, 2\\*3 \\* \\[x\\]"
        );
        let mut guide = Guide::new("grand-crusade", "1.0.0");
        guide.text = "Eat [[what]].".to_owned();
        let missing = |guide: &Guide| -> Vec<Need> {
            let needs = guide.needs(&library).into_iter();
            needs
                .filter(|(_, has)| !has)
                .map(|(need, _)| need)
                .collect()
        };
        assert_eq!(
            missing(&guide),
            [Need::Name, Need::Summary, Need::Topic, Need::Mentions]
        );
        guide.text = format!("Eat [[{id}]].");
        guide.name = "Food".to_owned();
        guide.summary = "What to eat".to_owned();
        guide.topic = "beginner".to_owned();
        assert_eq!(missing(&guide), []);
    }

    #[test]
    fn a_button_changes_the_selection() {
        let place = |text: &str, from, to, tool, words| {
            let placed = place(text, from, to, tool, words);
            (placed.text, placed.from, placed.to)
        };
        let gives = |text: &str, from, to| (text.to_owned(), from, to);
        assert_eq!(place("a bc d", 4, 2, "bold", ""), gives("a **bc** d", 4, 6));
        assert_eq!(place("é", 1, 9, "italic", ""), gives("*é*", 1, 3));
        assert_eq!(
            place("a\nb\nc", 3, 3, "heading", ""),
            gives("a\n# b\nc", 5, 5)
        );
        assert_eq!(place("# b", 2, 2, "heading", ""), gives("b", 1, 1));
        assert_eq!(place("a\nb", 0, 3, "list", ""), gives("- a\n- b", 7, 7));
        assert_eq!(
            place("Eat .", 4, 4, "mention", "Pie"),
            gives("Eat [[Pie]].", 11, 11)
        );
        assert_eq!(
            place("ab\nc", 1, 1, "video", "V"),
            gives("ab\n\nV\n\nc", 7, 7)
        );
        assert_eq!(place("", 0, 0, "deck", "D"), gives("D\n\n", 3, 3));
    }
}
