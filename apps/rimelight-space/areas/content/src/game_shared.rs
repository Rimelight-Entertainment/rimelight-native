//! What players share from Rimelight Companion (`/p/:key/content/shared`), for the moderators: the reported decks and guides first, and the
//! featured, removed and other ones. A dialog keeps, removes, restores or features one.

use serde_json::json;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use space_client::api::ApiClient;
use space_client::error::ClientError;
use space_client::game_content::{SharedDeck, SharedDecks};
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource, decode_picture, error_text};
use std::sync::{Arc, Mutex};

use crate::game_releases::day_text;

/// The lists, as the server names them, with their labels.
const VIEWS: [(&str, &str); 4] = [
    ("reported", "Reported"),
    ("everyone", "Everything public"),
    ("featured", "Picked by staff"),
    ("removed", "Removed"),
];

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedLine {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub author: String,
    pub reports: String,
    pub changed: String,
}

/// The dialog as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedView {
    pub title: String,
    /// The author's notes, or the guide.
    pub text: String,
    /// Who made it, for which version and who sees it, a line each.
    pub facts: String,
    /// The open reports, a line each.
    pub reports: String,
    pub removed: bool,
    pub featured: bool,
    pub can_feature: bool,
    /// The author can be stopped from sharing.
    pub can_block: bool,
}

/// What the moderator does with a deck.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    /// `keep`, `remove`, `restore`, `feature` or `unfeature`.
    pub action: String,
    /// Why it is removed. The author reads it.
    pub reason: String,
    /// Also stops the author from sharing.
    pub block: bool,
}

/// Each list, and how many are reported.
fn views(list: &SharedDecks) -> Vec<(String, String)> {
    let label = |(view, label): &(&str, &str)| match *view {
        "reported" => (view.to_string(), format!("{label} ({})", list.reported)),
        _ => (view.to_string(), label.to_string()),
    };
    VIEWS.iter().map(label).collect()
}

fn author(deck: &SharedDeck) -> String {
    let left = || "Former player".to_string();
    deck.author.clone().unwrap_or_else(left)
}

fn line(deck: &SharedDeck) -> SharedLine {
    SharedLine {
        id: deck.address.clone(),
        name: deck.name.clone(),
        kind: match deck.kind.as_str() {
            "guide" => "Guide".into(),
            _ => "Deck".into(),
        },
        author: author(deck),
        reports: match deck.reports.len() {
            0 => String::new(),
            count => count.to_string(),
        },
        changed: day_text(&deck.updated_at),
    }
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "offensive" => "Offensive",
        "spam" => "Spam or advertisement",
        "personal" => "Someone's personal details",
        "illegal" => "Against the law",
        _ => "Something else",
    }
}

fn view(deck: &SharedDeck) -> SharedView {
    let seen_by = match deck.visibility.as_str() {
        "everyone" => "Everyone",
        "link" => "Who has the link",
        _ => "Only its author",
    };
    let facts = [
        ("Author", author(deck)),
        ("About the author", deck.about.clone()),
        ("Made for version", deck.version.clone()),
        ("Shared with", seen_by.into()),
        ("Link", format!("rimelight.com/b/{}", deck.address)),
        (
            "Removed because",
            deck.removed_reason.clone().unwrap_or_default(),
        ),
        (
            "The author",
            match deck.blocked {
                true => "can't share any more".into(),
                false => String::new(),
            },
        ),
    ];
    let facts = facts.into_iter().filter(|(_, value)| !value.is_empty());
    let facts = facts.map(|(label, value)| format!("{label}: {value}"));
    let reports = deck
        .reports
        .iter()
        .map(|report| match report.text.as_str() {
            "" => kind_label(&report.kind).to_string(),
            text => format!("{}: {text}", kind_label(&report.kind)),
        });
    let removed = deck.removed_reason.is_some();
    SharedView {
        title: deck.name.clone(),
        text: deck.notes.clone(),
        facts: facts.collect::<Vec<_>>().join("\n"),
        reports: reports.collect::<Vec<_>>().join("\n"),
        removed,
        featured: deck.featured,
        can_feature: !removed && deck.visibility == "everyone",
        can_block: deck.author.is_some() && !deck.blocked,
    }
}

/// The window side of the page.
pub trait SharedWindow: slint::ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_error(&self, text: &str);
    fn show_decks(&self, views: Vec<(String, String)>, rows: Vec<SharedLine>);
    /// Opens the dialog. None closes it.
    fn show_deck(&self, deck: Option<SharedView>);
    /// The pictures of the guide in the dialog, as they arrive.
    fn show_pictures(&self, pictures: Vec<SharedPixelBuffer<Rgba8Pixel>>);
    fn show_busy(&self, busy: bool);
    fn show_dialog_error(&self, text: &str);
    fn on_reload(&self, f: impl Fn() + 'static);
    /// Gets the list and the words to look for.
    fn on_look(&self, f: impl Fn(String, String) + 'static);
    fn on_open(&self, f: impl Fn(String) + 'static);
    fn on_decide(&self, f: impl Fn(Decision) + 'static);
    fn on_cancel(&self, f: impl Fn() + 'static);
}

struct State {
    /// Counts the loads, so a late answer to an old one is dropped.
    generation: u64,
    view: String,
    words: String,
    list: SharedDecks,
    /// The address of the one in the dialog.
    open: Option<String>,
}

/// The page of shared decks. Clones share the state.
pub struct Shared<W: SharedWindow> {
    ui: slint::Weak<W>,
    data: DataCell,
    state: Arc<Mutex<State>>,
}

impl<W: SharedWindow> Clone for Shared<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            state: self.state.clone(),
        }
    }
}

/// Wires the page's callbacks on `ui`. `data` is the session's slot, as the other pages use it.
pub fn wire<W: SharedWindow>(ui: &W, data: DataCell) -> Shared<W> {
    let page = Shared {
        ui: ui.as_weak(),
        data,
        state: Arc::new(Mutex::new(State {
            generation: 0,
            view: VIEWS[0].0.into(),
            words: String::new(),
            list: SharedDecks::default(),
            open: None,
        })),
    };
    let p = page.clone();
    ui.on_reload(move || p.load());
    let p = page.clone();
    ui.on_look(move |view, words| {
        {
            let mut s = lock(&p.state);
            (s.view, s.words) = (view, words);
        }
        p.load();
    });
    let p = page.clone();
    ui.on_open(move |address| p.open(&address));
    let p = page.clone();
    ui.on_decide(move |decision| p.decide(decision));
    let p = page.clone();
    ui.on_cancel(move || p.close());
    page
}

impl<W: SharedWindow> Shared<W> {
    /// Sends the decision, if there is one, and reads the list that is chosen.
    fn run(&self, decision: Option<(String, Decision)>) {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        let (Some(ui), Some(source)) = (self.ui.upgrade(), source) else {
            return;
        };
        let (generation, view, words) = {
            let mut s = lock(&self.state);
            s.generation += 1;
            (s.generation, s.view.clone(), s.words.clone())
        };
        ui.show_busy(true);
        ui.show_error("");
        ui.show_dialog_error("");
        let state = self.state.clone();
        let work = move |api: Arc<ApiClient>, token: String| async move {
            if let Some((address, d)) = decision {
                let body = json!({ "action": d.action, "reason": d.reason, "block": d.block });
                api.decide_shared_deck(&token, &address, body).await?;
            }
            api.shared_decks(&token, &view, &words).await
        };
        let done = move |ui: &W, result: Result<SharedDecks, ClientError>| {
            let mut s = lock(&state);
            if s.generation != generation {
                return;
            }
            ui.show_busy(false);
            match result {
                Ok(list) => {
                    ui.show_state(match list.builds.len() {
                        0 => LoadState::Empty,
                        _ => LoadState::Loaded,
                    });
                    ui.show_decks(views(&list), list.builds.iter().map(line).collect());
                    (s.list, s.open) = (list, None);
                    drop(s);
                    ui.show_deck(None);
                }
                Err(e) if s.open.is_some() => ui.show_dialog_error(&error_text(&e)),
                Err(e) => {
                    ui.show_state(LoadState::Error);
                    ui.show_error(&error_text(&e));
                }
            }
        };
        source.fetch(&self.ui, work, done);
    }

    pub fn load(&self) {
        if let Some(ui) = self.ui.upgrade() {
            ui.show_state(LoadState::Loading);
        }
        lock(&self.state).open = None;
        self.run(None);
    }

    fn open(&self, address: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (shown, hashes) = {
            let mut s = lock(&self.state);
            let Some(found) = s.list.builds.iter().find(|x| x.address == address) else {
                return;
            };
            let shown = (view(found), found.pictures.clone());
            s.open = Some(address.into());
            shown
        };
        ui.show_dialog_error("");
        ui.show_pictures(Vec::new());
        ui.show_deck(Some(shown));
        if !hashes.is_empty() {
            self.load_pictures(address.into(), hashes);
        }
    }

    /// Gets the pictures of the guide at `address`. The moderator decides about them too.
    fn load_pictures(&self, address: String, hashes: Vec<String>) {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        let Some(source) = source else { return };
        let state = self.state.clone();
        let work = move |api: Arc<ApiClient>, token: String| async move {
            let mut pictures = Vec::new();
            for hash in &hashes {
                pictures.push(decode_picture(&api.player_picture(&token, hash).await?)?);
            }
            Ok(pictures)
        };
        let done = move |ui: &W, result: Result<Vec<_>, ClientError>| {
            if lock(&state).open.as_ref() != Some(&address) {
                return;
            }
            match result {
                Ok(pictures) => ui.show_pictures(pictures),
                Err(e) => ui.show_dialog_error(&error_text(&e)),
            }
        };
        source.fetch(&self.ui, work, done);
    }

    fn decide(&self, decision: Decision) {
        let open = lock(&self.state).open.clone();
        if let Some(address) = open {
            self.run(Some((address, decision)));
        }
    }

    fn close(&self) {
        lock(&self.state).open = None;
        if let Some(ui) = self.ui.upgrade() {
            ui.show_deck(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deck_says_what_was_reported_and_what_can_be_done() {
        let mut deck: SharedDeck = serde_json::from_value(json!({
            "address": "bcdf2345", "kind": "guide", "pictures": ["ab"], "name": "Wolves", "notes": "Be quick.", "version": "0.1.0", "visibility": "everyone",
            "updated_at": "2026-12-25T10:00:00.000Z", "featured": false, "removed_reason": null, "author": "Ana",
            "about": "", "blocked": false,
            "reports": [{ "kind": "spam", "text": "It sells gold" }, { "kind": "illegal", "text": "" }],
        }))
        .unwrap();
        assert_eq!(line(&deck).reports, "2");
        assert_eq!(line(&deck).kind, "Guide");
        let v = view(&deck);
        assert_eq!(
            v.reports,
            "Spam or advertisement: It sells gold\nAgainst the law"
        );
        assert!(
            v.facts
                .starts_with("Author: Ana\nMade for version: 0.1.0\nShared with: Everyone")
        );
        assert!(!v.removed && v.can_feature && v.can_block);
        (deck.removed_reason, deck.author) = (Some("Spam".into()), None);
        let v = view(&deck);
        assert!(v.removed && !v.can_feature && !v.can_block);
        assert!(v.facts.contains("Author: Former player") && v.facts.ends_with("because: Spam"));
    }
}
