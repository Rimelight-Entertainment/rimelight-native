//! The player's Tale C decks behind their pages (ui/decks.slint). Every change is saved at once.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use companion_core::Language;
use companion_core::decks::{Card, CardKind, CodeError, Deck, Rule, Shelf, order_of};
use companion_core::nav::{Area, Route};
use companion_core::online::address_in;
use companion_core::pack::{Library, fold};
use companion_core::store::Content;
use rimelight_ui_kit::toast::{Tone, announce};
use slint::{ComponentHandle as _, SharedString};

use crate::generated::{
    AppWindow, Companion, CurveBar, DeckCard, DeckRule, DeckView, Decks, LinkRow, SelectItem,
    TableDataRow,
};
use crate::online;
use crate::pages::{ask, language, model, version_name};

thread_local! {
    static SHELF: RefCell<Option<Shelf<Deck>>> = const { RefCell::new(None) };
}

/// Runs `f` on the decks. `None` before they are read.
fn on_shelf<T>(f: impl FnOnce(&mut Shelf<Deck>) -> T) -> Option<T> {
    SHELF.with(|shelf| shelf.borrow_mut().as_mut().map(f))
}

/// The deck a route is about.
pub fn deck_at(route: &str) -> Option<Deck> {
    match Route::parse(route) {
        Some(Route::Deck(id)) => on_shelf(|shelf| shelf.get(&id).cloned())?,
        _ => None,
    }
}

/// The name of the deck a route is about, when it has one.
pub fn name_of(route: &Route) -> Option<String> {
    let Route::Deck(id) = route else { return None };
    let name = on_shelf(|shelf| shelf.get(id).map(|deck| deck.name.clone()))??;
    Some(name).filter(|name| !name.trim().is_empty())
}

/// Every deck on this computer.
pub fn all_decks() -> Vec<Deck> {
    on_shelf(|shelf| shelf.all.clone()).unwrap_or_default()
}

fn save(shelf: &Shelf<Deck>) {
    if let Err(reason) = shelf.save() {
        rimelight_platform::log_line(&format!("the decks: {reason}"));
        let text = "Your decks could not be saved";
        announce(
            Tone::Danger,
            language().pick(text, "Não foi possível salvar seus baralhos"),
        );
    }
}

fn show_again(ui: &AppWindow) {
    let global = ui.global::<Decks>();
    global.set_revision(global.get_revision().wrapping_add(1));
}

/// Changes a deck, keeps it, and shows it again.
pub fn change(ui: &AppWindow, id: &str, f: impl FnOnce(&mut Deck)) {
    on_shelf(|shelf| {
        if let Some(deck) = shelf.get_mut(id) {
            f(deck);
            save(shelf);
        }
    });
    show_again(ui);
}

/// Forgets that decks are on the website: the account they were shared with is gone.
pub fn unshare_all(ui: &AppWindow) {
    on_shelf(|shelf| {
        for deck in &mut shelf.all {
            deck.shared = None;
        }
        save(shelf);
    });
    show_again(ui);
}

/// Puts a new deck with the others and opens it.
pub fn put(ui: &AppWindow, deck: Deck) {
    let id = on_shelf(|shelf| {
        let id = shelf.put(deck);
        save(shelf);
        id
    });
    show_again(ui);
    if let Some(id) = id {
        open(ui, &Route::Deck(id));
    }
}

fn open(ui: &AppWindow, route: &Route) {
    ui.global::<Companion>().invoke_open(route.path().into());
}

/// The id of the deck that is shared at this address.
pub fn shared_as(address: &str) -> Option<String> {
    let here = |deck: &&Deck| deck.shared.as_ref().is_some_and(|s| s.address == address);
    on_shelf(|shelf| Some(shelf.all.iter().find(here)?.id.clone()))?
}

/// Reads the decks in `folder` and answers the pages. `renamed` runs when the name of a deck changes.
pub fn start(ui: &AppWindow, folder: &Path, renamed: impl Fn() + 'static) {
    SHELF.with(|shelf| *shelf.borrow_mut() = Some(Shelf::load(folder)));
    let global = ui.global::<Decks>();
    global.on_all(|_| model(ask(all)));
    global.on_view(|route, _| {
        deck_at(&route).map_or_else(DeckView::default, |deck| ask(|c, l| view(c, l, &deck)))
    });
    global.on_cards(|route, query, kind, cost, _| {
        let deck = deck_at(&route).unwrap_or_default();
        model(ask(|c, l| {
            choice(&c.library, l, &deck, &query, &kind, &cost)
        }))
    });
    global.on_heroes(|_| model(ask(|c, l| heroes(&c.library, l))));
    global.on_kinds(|_| model(ask(|c, l| kinds(&c.library, l))));
    global.on_costs(|_| model(ask(|c, _| costs(&c.library))));

    // Changes the deck of a route, keeps it, and shows it again.
    let weak = ui.as_weak();
    let change = Rc::new(move |route: &str, f: &dyn Fn(&mut Deck)| {
        let Some(Route::Deck(id)) = Route::parse(route) else {
            return;
        };
        if let Some(ui) = weak.upgrade() {
            self::change(&ui, &id, f);
        }
    });

    let weak = ui.as_weak();
    global.on_create(move || {
        if let Some(ui) = weak.upgrade() {
            let name = language().pick("New deck", "Novo baralho");
            put(&ui, Deck::new(name, &version()));
        }
    });
    let weak = ui.as_weak();
    global.on_bring_in(move |code| {
        let Some(ui) = weak.upgrade() else {
            return "".into();
        };
        if let Some(address) = address_in(&code) {
            open(&ui, &Route::Build(address.to_owned()));
            return "".into();
        }
        let read = ask(|c, _| Some(Deck::from_code(&code, &c.library)));
        let wrong = match read {
            Some(Ok(deck)) => {
                put(&ui, deck);
                ""
            }
            Some(Err(CodeError::NotACode)) => "not-a-code",
            Some(Err(CodeError::Unknown)) => "unknown",
            Some(Err(CodeError::Broken)) | None => "broken",
        };
        wrong.into()
    });
    let weak = ui.as_weak();
    global.on_duplicate(move |route| {
        if let (Some(ui), Some(deck)) = (weak.upgrade(), deck_at(&route)) {
            let name = language()
                .pick("{} (copy)", "{} (cópia)")
                .replace("{}", &deck.name);
            let copy = Deck {
                id: Deck::new("", "").id,
                name,
                shared: None,
                ..deck
            };
            put(&ui, copy);
        }
    });
    let set = change.clone();
    global.on_add(move |route, card, by| set(&route, &|deck| deck.add(&card, by)));
    let set = change.clone();
    global.on_set_hero(move |route, card| {
        let hero = Some(card.to_string()).filter(|card| !card.is_empty());
        set(&route, &|deck| deck.hero = hero.clone());
    });
    let set = change.clone();
    global.on_rename(move |route, name| {
        set(&route, &|deck| deck.name = name.to_string());
        renamed();
    });
    let set = change.clone();
    global.on_write(move |route, notes| set(&route, &|deck| deck.notes = notes.to_string()));
    let set = change.clone();
    global.on_checked(move |route| set(&route, &|deck| deck.version = version()));
    global.on_drop_gone(move |route| {
        change(&route, &|deck| {
            ask(|c, _| deck.drop_gone(&c.library));
        });
    });
    let weak = ui.as_weak();
    global.on_copy_code(move |route| {
        if let Some(ui) = weak.upgrade() {
            copy_code(&ui, &route);
        }
    });
    let weak = ui.as_weak();
    global.on_remove(move |route| {
        if let Some(Route::Deck(id)) = Route::parse(&route) {
            on_shelf(|shelf| {
                shelf.remove(&id);
                save(shelf);
            });
            if let Some(ui) = weak.upgrade() {
                show_again(&ui);
                open(&ui, &Route::MyDecks);
            }
        }
    });
    let weak = ui.as_weak();
    global.on_follow_original(move |route, take| {
        if let Some(ui) = weak.upgrade() {
            online::follow_original(&ui, &route, take);
        }
    });
}

/// Puts the code of a route's deck on the clipboard and says so.
pub fn copy_code(ui: &AppWindow, route: &str) {
    let code = deck_at(route).and_then(|deck| ask(|c, _| deck.code(&c.library)));
    let language = language();
    if let Some(code) = code {
        ui.invoke_copy_text(code.into());
        announce(
            Tone::Success,
            language.pick("Code copied", "Código copiado"),
        );
    } else {
        announce(
            Tone::Danger,
            language.pick(
                "A card in this deck isn't in the game any more, so it has no code",
                "Uma carta deste baralho não está mais no jogo, então ele não tem código",
            ),
        );
    }
}

/// The version of the game the app shows.
fn version() -> String {
    ask(|content, _| content.library.version.clone())
}

fn all(content: &Content, language: Language) -> Vec<TableDataRow> {
    let row = |deck: &Deck| {
        let hero = deck.hero(&content.library);
        let hero = hero.and_then(|card| content.library.name(language, &card.id));
        let name = match deck.name.trim() {
            "" => language.pick("Deck", "Baralho"),
            name => name,
        };
        let shared = deck.shared.as_ref();
        let shared = shared.map(|shared| shared_with(&shared.visibility, language));
        let cells: [SharedString; 5] = [
            name.into(),
            hero.unwrap_or_default().into(),
            deck.total().to_string().into(),
            state(content, language, deck).into(),
            shared.unwrap_or_default().into(),
        ];
        TableDataRow {
            id: deck.id.as_str().into(),
            cells: model(cells.to_vec()),
            icon: Route::MyDecks.icon(None).into(),
            ..Default::default()
        }
    };
    all_decks().iter().map(row).collect()
}

/// Who sees something the player shares.
pub fn shared_with(visibility: &str, language: Language) -> &'static str {
    match visibility {
        "everyone" => language.pick("Everyone", "Todos"),
        "link" => language.pick("Who has the link", "Quem tem o link"),
        _ => language.pick("Only you", "Só você"),
    }
}

/// What the player should do about a deck, in a few words.
pub fn state(content: &Content, language: Language, deck: &Deck) -> &'static str {
    let library = &content.library;
    let fits = |rule: &Rule| rule.fits(deck, library);
    if !deck.rules(library).iter().all(fits) {
        language.pick("Not finished", "Incompleto")
    } else if !deck.changed_in(&content.notes).is_empty() {
        language.pick("Its cards changed", "As cartas mudaram")
    } else {
        language.pick("Up to date", "Atualizado")
    }
}

fn kind_icon(kind: CardKind) -> &'static str {
    match kind {
        CardKind::Hero => "user-round",
        CardKind::Monster => "bug",
        CardKind::Spell => "sparkles",
        CardKind::Enchantment => "star",
        CardKind::Equipment => "shield",
        CardKind::Landmark => "landmark",
        CardKind::Saga => "book-open",
    }
}

fn card_row(library: &Library, language: Language, card: &Card, count: u32) -> Option<DeckCard> {
    let page = library.page_of(language, &card.id)?.page;
    Some(DeckCard {
        id: card.id.as_str().into(),
        name: page.name.as_str().into(),
        detail: card.kind.label(language).into(),
        icon: kind_icon(card.kind).into(),
        route: Route::Page(page.address.clone()).path().into(),
        cost: card
            .cost
            .map(|cost| cost.to_string())
            .unwrap_or_default()
            .into(),
        count: count as i32,
    })
}

pub fn view(content: &Content, language: Language, deck: &Deck) -> DeckView {
    let library = &content.library;
    let hero = deck.hero(library);
    let page = hero.and_then(|card| library.page_of(language, &card.id));
    let page = page.map(|hit| hit.page);
    let lines = deck.lines(library, language).into_iter();
    let rules = deck.rules(library).into_iter().map(|rule| {
        let (kind, count) = match rule {
            Rule::Hero => ("hero", 0),
            Rule::Cards => ("cards", 0),
            Rule::Gone(count) => ("gone", count),
        };
        DeckRule {
            kind: kind.into(),
            fits: rule.fits(deck, library),
            count: count as i32,
        }
    });
    let curve = deck.curve(library);
    let highest = curve.iter().map(|(_, count)| *count).max();
    let highest = highest.unwrap_or_default().max(1);
    let curve = curve.into_iter().map(|(cost, count)| CurveBar {
        cost: cost.to_string().into(),
        count: count as i32,
        share: count as f32 / highest as f32,
    });
    let kinds = deck
        .kinds(library)
        .into_iter()
        .map(|(kind, count)| LinkRow {
            label: kind.plural(language).into(),
            detail: count.to_string().into(),
            ..Default::default()
        });
    let changed = deck.changed_in(&content.notes).into_iter();
    let changed = changed.map(|notes| LinkRow {
        label: version_name(&notes.release, language),
        route: Route::Version(Area::TaleC, notes.release.version.clone())
            .path()
            .into(),
        ..Default::default()
    });
    DeckView {
        known: true,
        name: deck.name.as_str().into(),
        notes: deck.notes.as_str().into(),
        hero: hero.map(|card| card.id.as_str().into()).unwrap_or_default(),
        hero_route: page
            .map(|page| Route::Page(page.address.clone()).path().into())
            .unwrap_or_default(),
        total: deck.total() as i32,
        version: deck.version.as_str().into(),
        cards: model(
            lines
                .filter_map(|line| card_row(library, language, line.card, line.count))
                .collect(),
        ),
        rules: model(rules.collect()),
        curve: model(curve.collect()),
        kinds: model(kinds.collect()),
        changed: model(changed.collect()),
        original: online::original_view(content, language, deck),
        share: online::share_view(deck),
    }
}

/// The cards the game has now that go in a deck: all but the heroes.
fn playable(library: &Library) -> impl Iterator<Item = &Card> {
    library
        .cards()
        .filter(|card| card.kind != CardKind::Hero && !card.retired)
}

fn choice(
    library: &Library,
    language: Language,
    deck: &Deck,
    query: &str,
    kind: &str,
    cost: &str,
) -> Vec<DeckCard> {
    let (query, kind) = (fold(query), CardKind::from_id(kind));
    let cost: Option<u32> = cost.parse().ok();
    let cards = playable(library)
        .filter(|card| kind.is_none_or(|kind| card.kind == kind))
        .filter(|card| cost.is_none() || card.cost == cost);
    let mut found: Vec<(&Card, &str)> = cards
        .filter_map(|card| Some((card, library.name(language, &card.id)?)))
        .filter(|(_, name)| {
            let name = fold(name);
            query.split_whitespace().all(|word| name.contains(word))
        })
        .collect();
    found.sort_by_cached_key(|(card, name)| order_of(card, name));
    let rows = found.into_iter();
    rows.filter_map(|(card, _)| card_row(library, language, card, deck.count(&card.id)))
        .collect()
}

fn option(value: &str, label: &str) -> SelectItem {
    SelectItem {
        value: value.into(),
        label: label.into(),
        ..Default::default()
    }
}

fn heroes(library: &Library, language: Language) -> Vec<SelectItem> {
    let heroes = library.cards();
    let heroes = heroes.filter(|card| card.kind == CardKind::Hero && !card.retired);
    let mut heroes: Vec<(&str, &str)> = heroes
        .filter_map(|card| Some((library.name(language, &card.id)?, card.id.as_str())))
        .collect();
    heroes.sort_by_cached_key(|(name, _)| fold(name));
    let heroes = heroes.into_iter();
    heroes.map(|(name, id)| option(id, name)).collect()
}

fn kinds(library: &Library, language: Language) -> Vec<SelectItem> {
    let there = |kind: &CardKind| playable(library).any(|card| card.kind == *kind);
    let kinds = CardKind::ALL.into_iter().filter(there);
    kinds
        .map(|kind| option(kind.id(), kind.label(language)))
        .collect()
}

fn costs(library: &Library) -> Vec<SelectItem> {
    let mut costs: Vec<u32> = playable(library).filter_map(|card| card.cost).collect();
    costs.sort_unstable();
    costs.dedup();
    let costs = costs.into_iter().map(|cost| cost.to_string());
    costs.map(|cost| option(&cost, &cost)).collect()
}

#[cfg(test)]
mod tests {
    use companion_core::notes::Notes;
    use slint::Model as _;

    use super::*;

    /// Invented cards: no names or numbers of the game are in this repository.
    const PACK: &str = r#"{ "format": 1,
        "types": { "Card": {
            "queen": { "code": 120001, "rules": { "case": "hero", "life": 20 } },
            "wolf": { "code": 120002, "rules": { "case": "monster", "mana_cost": 2 } },
            "bear": { "code": 120003, "rules": { "case": "monster", "mana_cost": 4 } },
            "bolt": { "code": 120004, "rules": { "case": "spell", "mana_cost": 2 } },
            "old": { "code": 120005, "retired": true, "rules": { "case": "spell", "mana_cost": 9 } } } },
        "wiki": { "en": [
        { "type": "Card", "label": "Card", "plural": "Cards", "address": "cards", "pages": [
            { "id": "queen", "name": "Queen", "address": "cards/queen", "image": null },
            { "id": "wolf", "name": "Énorme Wolf", "address": "cards/wolf", "image": null },
            { "id": "bear", "name": "Bear", "address": "cards/bear", "image": null },
            { "id": "bolt", "name": "Bolt", "address": "cards/bolt", "image": null },
            { "id": "old", "name": "Old", "address": "cards/old", "image": null, "retired": true } ] }
    ] } }"#;

    fn sample() -> Content {
        let notes = r#"{ "version": "1.1.0", "date": "2026-12-24T10:00:00Z", "first": false, "text": {}, "changes": [
            { "id": "wolf", "type": "Card", "address": "cards/wolf", "en": { "name": "Wolf", "kind": "changed", "facts": [] } } ] }"#;
        Content {
            library: Library::read(PACK.as_bytes(), "1.1.0").expect("a pack"),
            notes: vec![Notes::read(notes.as_bytes()).expect("the notes")],
        }
    }

    #[test]
    fn the_cards_are_found_by_name_type_and_cost() {
        let library = sample().library;
        let mut deck = Deck::default();
        deck.add("bear", 2);
        let find = |query, kind, cost| -> Vec<(String, i32)> {
            let cards = choice(&library, Language::English, &deck, query, kind, cost);
            let cards = cards.into_iter();
            cards
                .map(|card| (card.id.to_string(), card.count))
                .collect()
        };
        let row = |id: &str, count| (id.to_owned(), count);
        // By cost, then by name. The hero and the retired card aren't there.
        assert_eq!(
            find("", "", ""),
            [row("bolt", 0), row("wolf", 0), row("bear", 2)]
        );
        assert_eq!(find("wolf enorme", "", ""), [row("wolf", 0)]);
        assert_eq!(find("", "monster", "2"), [row("wolf", 0)]);
        assert!(find("queen", "", "").is_empty());
        assert_eq!(costs(&library).len(), 2);
        assert_eq!(kinds(&library, Language::English).len(), 2);
        assert_eq!(heroes(&library, Language::English).len(), 1);
    }

    #[test]
    fn a_deck_says_what_is_missing_and_what_changed() {
        let content = sample();
        let mut deck = Deck::new("Pack", "1.0.0");
        let say = |deck: &Deck| state(&content, Language::English, deck);
        assert_eq!(say(&deck), "Not finished");
        deck.hero = Some("queen".to_owned());
        deck.add("wolf", 3);
        deck.add("bear", 1);
        assert_eq!(say(&deck), "Its cards changed");

        let shown = view(&content, Language::English, &deck);
        assert_eq!(shown.hero_route, "/db/cards/queen");
        assert_eq!((shown.total, shown.cards.row_count()), (4, 2));
        let bars: Vec<(i32, f32)> = shown.curve.iter().map(|b| (b.count, b.share)).collect();
        assert_eq!(bars, [(3, 1.0), (0, 0.0), (1, 1.0 / 3.0)]);
        let changed: Vec<_> = shown.changed.iter().map(|row| row.route).collect();
        assert_eq!(changed, ["/tale-c/notes/1.1.0"]);

        deck.version = "1.1.0".to_owned();
        assert_eq!(say(&deck), "Up to date");
        deck.add("old", 1);
        assert_eq!(say(&deck), "Not finished");
    }
}
