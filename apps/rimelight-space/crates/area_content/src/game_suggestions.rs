//! What players suggest about the wiki (`/p/:key/content/suggestions`): the queue by status, and a dialog that decides about one.
//! An accepted suggestion names the record whose draft has the fix, and the release with that draft makes it released.

use serde_json::{Value, json};
use space_client::api::ApiClient;
use space_client::error::ClientError;
use space_client::game_content::{GameSuggestion, GameSuggestions};
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource, error_text};
use std::sync::{Arc, Mutex};

use crate::game_releases::day_text;

/// The statuses, as the server names them, with their labels.
const STATUSES: [(&str, &str); 5] = [
    ("new", "New"),
    ("in_review", "In review"),
    ("accepted", "Accepted"),
    ("declined", "Declined"),
    ("released", "Released"),
];

/// One row of the table.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionLine {
    pub id: String,
    pub page: String,
    pub text: String,
    pub player: String,
    pub sent: String,
}

/// The dialog as the window shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SuggestionView {
    pub title: String,
    pub text: String,
    /// What it is about and what was decided, a line each.
    pub facts: String,
    /// The key of its record, which most fixes are in.
    pub key: String,
    pub can_review: bool,
    pub can_accept: bool,
    pub can_decline: bool,
}

/// Each status and how many there are.
fn statuses(list: &GameSuggestions) -> Vec<(String, String)> {
    let count = |status| list.counts.get(status).copied().unwrap_or_default();
    STATUSES
        .iter()
        .map(|(status, label)| (status.to_string(), format!("{label} ({})", count(*status))))
        .collect()
}

fn line(s: &GameSuggestion) -> SuggestionLine {
    SuggestionLine {
        id: s.id.clone(),
        page: s.name.clone(),
        text: s.text.split_whitespace().collect::<Vec<_>>().join(" "),
        player: s.player.clone().unwrap_or_default(),
        sent: day_text(&s.created_at),
    }
}

fn view(s: &GameSuggestion, can_decide: bool) -> SuggestionView {
    let facts = [
        ("Record", Some(&s.key)),
        ("Part", s.part.as_ref()),
        ("The page said", s.seen.as_ref()),
        ("Version", Some(&s.version)),
        ("Language", Some(&s.language)),
        ("Player", s.player.as_ref()),
        ("Decided by", s.decided_by.as_ref()),
        ("Fixed in the draft of", s.draft.as_ref()),
        ("Reason", s.reason.as_ref()),
        ("Released in", s.released_in.as_ref()),
    ];
    let facts = facts.into_iter().filter_map(|(label, value)| {
        let value = value.filter(|v| !v.is_empty())?;
        Some(format!("{label}: {value}"))
    });
    let is = |statuses: &[&str]| can_decide && statuses.contains(&s.status.as_str());
    SuggestionView {
        title: s.name.clone(),
        text: s.text.clone(),
        facts: facts.collect::<Vec<_>>().join("\n"),
        key: s.key.clone(),
        can_review: is(&["new", "accepted", "declined"]),
        can_accept: is(&["new", "in_review"]),
        can_decline: is(&["new", "in_review", "accepted"]),
    }
}

/// The window side of the page.
pub trait SuggestionsWindow: slint::ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_error(&self, text: &str);
    fn show_suggestions(&self, statuses: Vec<(String, String)>, rows: Vec<SuggestionLine>);
    /// Opens the dialog. None closes it.
    fn show_suggestion(&self, suggestion: Option<SuggestionView>);
    fn show_busy(&self, busy: bool);
    fn show_dialog_error(&self, text: &str);
    fn on_reload(&self, f: impl Fn() + 'static);
    fn on_status(&self, f: impl Fn(String) + 'static);
    fn on_open(&self, f: impl Fn(String) + 'static);
    fn on_review(&self, f: impl Fn() + 'static);
    /// Gets the key of the record whose draft has the fix.
    fn on_accept(&self, f: impl Fn(String) + 'static);
    /// Gets the reason, which the player reads.
    fn on_decline(&self, f: impl Fn(String) + 'static);
    fn on_cancel(&self, f: impl Fn() + 'static);
}

struct Shared {
    /// Counts the loads, so a late answer to an old one is dropped.
    generation: u64,
    status: String,
    list: GameSuggestions,
    /// The one in the dialog.
    open: Option<String>,
}

/// The suggestions page. Clones share the state.
pub struct Suggestions<W: SuggestionsWindow> {
    ui: slint::Weak<W>,
    data: DataCell,
    shared: Arc<Mutex<Shared>>,
}

impl<W: SuggestionsWindow> Clone for Suggestions<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the page's callbacks on `ui`. `data` is the session's slot, as the other pages use it.
pub fn wire<W: SuggestionsWindow>(ui: &W, data: DataCell) -> Suggestions<W> {
    let page = Suggestions {
        ui: ui.as_weak(),
        data,
        shared: Arc::new(Mutex::new(Shared {
            generation: 0,
            status: STATUSES[0].0.into(),
            list: GameSuggestions::default(),
            open: None,
        })),
    };
    let p = page.clone();
    ui.on_reload(move || p.load());
    let p = page.clone();
    ui.on_status(move |status| {
        lock(&p.shared).status = status;
        p.load();
    });
    let p = page.clone();
    ui.on_open(move |id| p.open(&id));
    let p = page.clone();
    ui.on_review(move || p.decide(json!({ "status": "in_review" })));
    let p = page.clone();
    ui.on_accept(move |key| p.decide(json!({ "status": "accepted", "draft": key.trim() })));
    let p = page.clone();
    ui.on_decline(move |why| p.decide(json!({ "status": "declined", "reason": why })));
    let p = page.clone();
    ui.on_cancel(move || p.close());
    page
}

impl<W: SuggestionsWindow> Suggestions<W> {
    /// Sends the decision, if there is one, and lists the status that is chosen.
    fn run(&self, decision: Option<(String, Value)>) {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        let (Some(ui), Some(source)) = (self.ui.upgrade(), source) else {
            return;
        };
        let (generation, status) = {
            let mut s = lock(&self.shared);
            s.generation += 1;
            (s.generation, s.status.clone())
        };
        ui.show_busy(true);
        ui.show_error("");
        ui.show_dialog_error("");
        let shared = self.shared.clone();
        let work = move |api: Arc<ApiClient>, token: String| async move {
            if let Some((id, body)) = decision {
                api.decide_game_suggestion(&token, &id, body).await?;
            }
            api.game_suggestions(&token, &status).await
        };
        let done = move |ui: &W, result: Result<GameSuggestions, ClientError>| {
            let mut s = lock(&shared);
            if s.generation != generation {
                return;
            }
            ui.show_busy(false);
            match result {
                Ok(list) => {
                    ui.show_state(match list.suggestions.len() {
                        0 => LoadState::Empty,
                        _ => LoadState::Loaded,
                    });
                    ui.show_suggestions(
                        statuses(&list),
                        list.suggestions.iter().map(line).collect(),
                    );
                    (s.list, s.open) = (list, None);
                    drop(s);
                    ui.show_suggestion(None);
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
        lock(&self.shared).open = None;
        self.run(None);
    }

    fn open(&self, id: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let shown = {
            let mut s = lock(&self.shared);
            let Some(found) = s.list.suggestions.iter().find(|x| x.id == id) else {
                return;
            };
            let shown = view(found, s.list.can_decide);
            s.open = Some(id.into());
            shown
        };
        ui.show_dialog_error("");
        ui.show_suggestion(Some(shown));
    }

    fn decide(&self, body: Value) {
        let open = lock(&self.shared).open.clone();
        if let Some(id) = open {
            self.run(Some((id, body)));
        }
    }

    fn close(&self) {
        lock(&self.shared).open = None;
        if let Some(ui) = self.ui.upgrade() {
            ui.show_suggestion(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_suggestion_offers_what_its_status_allows() {
        let mut s: GameSuggestion = serde_json::from_value(json!({
            "id": "1", "key": "fruit.apple", "name": "Apple", "version": "0.1.0", "language": "en", "part": "Cap",
            "seen": "42", "text": "It holds\n43.", "status": "new", "reason": null, "released_in": null,
            "created_at": "2026-12-23T10:00:00.000Z", "draft": null, "player": "Ada", "decided_by": null,
        }))
        .unwrap();
        let can = |s: &GameSuggestion, rights| {
            let v = view(s, rights);
            (v.can_review, v.can_accept, v.can_decline)
        };
        assert_eq!(can(&s, true), (true, true, true));
        assert_eq!(can(&s, false), (false, false, false));
        assert_eq!(line(&s).text, "It holds 43.");
        assert!(
            view(&s, true)
                .facts
                .contains("The page said: 42\nVersion: 0.1.0")
        );
        s.status = "in_review".into();
        assert_eq!(can(&s, true), (false, true, true));
        s.status = "declined".into();
        assert_eq!(can(&s, true), (true, false, false));
        s.status = "released".into();
        assert_eq!(can(&s, true), (false, false, false));
    }
}
