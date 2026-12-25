//! What happened on the website since the app last looked: a followed deck or guide changed, a followed author shared a new
//! one, or staff removed one of the player's. The bell lists it. It is kept on this computer.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::online::{Build, Mine};
use crate::store::{read_json, write_json};

/// The most that are kept.
const KEPT: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// Its author changed it.
    Changed,
    /// An author shared it.
    New,
    /// Staff removed it. It is the player's own.
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub what: What,
    /// The address of the deck or guide. There is one item for each, the last thing that happened to it.
    pub address: String,
    /// The Tale, when it is a guide.
    pub guide: Option<String>,
    pub name: String,
    pub author: Option<String>,
    /// In seconds since 1970.
    pub at: u64,
    pub unread: bool,
}

/// What the app knew when it last looked.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Seen {
    /// The revision of each followed deck and guide.
    decks: BTreeMap<String, u32>,
    authors: BTreeSet<String>,
    /// The player's own decks and guides that staff removed.
    removed: BTreeSet<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// None before the first look, which has nothing to compare with.
    seen: Option<Seen>,
    items: Vec<Item>,
}

pub struct News {
    path: PathBuf,
    kept: Kept,
}

impl News {
    /// Reads what is kept in `folder`. A file that can't be read is as good as none.
    pub fn load(folder: &Path) -> Self {
        let path = folder.join("news.json");
        let kept = read_json(&path).unwrap_or_default();
        Self { path, kept }
    }

    fn save(&self) {
        if let Some(folder) = self.path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        // Without the file the bell starts over next time, which does no harm.
        let _ = write_json(&self.path, &self.kept);
    }

    /// Newest first.
    pub fn items(&self) -> &[Item] {
        &self.kept.items
    }

    /// Compares what belongs to the player with the last time. Gives what is new since then.
    pub fn look(&mut self, mine: &Mine, now: u64) -> Vec<Item> {
        let first = self.kept.seen.is_none();
        let mut seen = self.kept.seen.take().unwrap_or_default();
        let mut fresh = Vec::new();
        let mut tell = |what, build: &Build| {
            fresh.push(Item {
                what,
                address: build.address.clone(),
                guide: build.tale.clone(),
                name: build.name.clone(),
                author: build.author.clone(),
                at: now,
                unread: true,
            });
        };
        for build in &mine.following {
            let was = seen.decks.insert(build.address.clone(), build.revision);
            let known = build.author.as_ref();
            let known = known.is_some_and(|author| seen.authors.contains(author));
            match was {
                Some(was) if build.revision > was => tell(What::Changed, build),
                // The decks an author had before the player followed them aren't news.
                None if known && !first => tell(What::New, build),
                _ => {}
            }
        }
        for build in &mine.builds {
            if !build.removed {
                seen.removed.remove(&build.address);
            } else if seen.removed.insert(build.address.clone()) {
                tell(What::Removed, build);
            }
        }
        let followed = mine.authors.iter().filter(|author| author.mark == "follow");
        seen.authors = followed.map(|author| author.name.clone()).collect();
        self.kept.seen = Some(seen);
        let items = &mut self.kept.items;
        items.retain(|item| fresh.iter().all(|new| new.address != item.address));
        items.splice(0..0, fresh.iter().cloned());
        items.truncate(KEPT);
        self.save();
        fresh
    }

    pub fn read(&mut self, address: &str) {
        for item in &mut self.kept.items {
            item.unread &= item.address != address;
        }
        self.save();
    }

    pub fn read_all(&mut self) {
        for item in &mut self.kept.items {
            item.unread = false;
        }
        self.save();
    }

    pub fn dismiss(&mut self, address: &str) {
        self.kept.items.retain(|item| item.address != address);
        self.save();
    }

    /// Starts over, for another player.
    pub fn forget(&mut self) {
        self.kept = Kept::default();
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::Known;

    fn build(address: &str, author: &str, revision: u32) -> Build {
        Build {
            address: address.to_owned(),
            name: address.to_uppercase(),
            author: Some(author.to_owned()),
            revision,
            ..Build::default()
        }
    }

    #[test]
    fn the_bell_tells_only_what_is_new() {
        let folder = std::env::temp_dir().join(format!("companion-news-{}", std::process::id()));
        let follow = |name: &str| Known {
            name: name.to_owned(),
            mark: "follow".to_owned(),
        };
        let mut mine = Mine {
            following: vec![build("a", "Ana", 1), build("b", "Bo", 4)],
            authors: vec![follow("Ana")],
            ..Mine::default()
        };
        let told = |news: &mut News, mine: &Mine, now| -> Vec<(What, String)> {
            let fresh = news.look(mine, now).into_iter();
            fresh.map(|item| (item.what, item.address)).collect()
        };
        let mut news = News::load(&folder);
        assert_eq!(told(&mut news, &mine, 1), []);
        assert_eq!(told(&mut news, &mine, 2), []);

        // Ana shares another and changes the first. Following Cai brings old decks, which aren't news.
        mine.following[0].revision = 2;
        mine.following
            .extend([build("c", "Ana", 1), build("d", "Cai", 7)]);
        mine.authors.push(follow("Cai"));
        let mut news = News::load(&folder);
        let expected = [(What::Changed, "a".into()), (What::New, "c".into())];
        assert_eq!(told(&mut news, &mine, 3), expected);
        assert_eq!(told(&mut news, &mine, 4), []);

        // Staff removes one of the player's, once.
        let mut own = build("e", "Me", 1);
        own.removed = true;
        mine.builds = vec![own];
        mine.following[0].revision = 3;
        let expected = [(What::Changed, "a".into()), (What::Removed, "e".into())];
        assert_eq!(told(&mut news, &mine, 5), expected);
        let items: Vec<&str> = news.items().iter().map(|i| i.address.as_str()).collect();
        assert_eq!(items, ["a", "e", "c"]);

        news.read("a");
        news.dismiss("c");
        let news = News::load(&folder);
        let unread: Vec<bool> = news.items().iter().map(|item| item.unread).collect();
        assert_eq!(unread, [false, true]);
        let _ = fs::remove_dir_all(&folder);
    }
}
