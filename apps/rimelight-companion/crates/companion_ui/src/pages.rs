//! The content behind the pages (ui/pages.slint): the pack and notes this window shows, the thread that keeps them up to date, and
//! the answers to the pages' questions. It all lives on the window's thread; the worker threads hand their results over.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use companion_core::Language;
use companion_nav::{Area, Route, kind_icon, side_bar};
use companion_core::notes::{Change, Kind, Notes, Release, Verdict};
use companion_core::pack::{Block, Library, Page, markdown, plain};
use companion_core::store::{Content, Store, Update};
use slint::{ComponentHandle as _, Image, ModelRc, SharedString, StyledText, VecModel};

use crate::generated::{
    AppWindow, ChangeGroup, ChangeRow, Companion, ContentState, FactGroup, FactRow, LinkRow,
    ListData, RecordView, TableColumn, TableDataRow, TextRow, VersionView,
};

/// How often the app looks for a new version of the game.
const LOOK_AGAIN: Duration = Duration::from_secs(600);
/// The columns of a list beside the name.
const COLUMNS: usize = 3;
/// The changes Home shows of the newest version.
const HOME_CHANGES: usize = 6;
/// The versions a version's page links to.
const OLDER: usize = 12;
/// Two texts longer than this together are drawn under each other.
const LONG: usize = 44;

/// What the window shows.
#[derive(Default)]
struct Shown {
    content: Option<Rc<Content>>,
    language: Language,
    store: Option<Arc<Store>>,
    /// The pictures by hash. `None` while one is on its way, or when it can't be had.
    pictures: HashMap<String, Option<Image>>,
    wake: Option<mpsc::Sender<()>>,
}

thread_local! {
    static SHOWN: RefCell<Shown> = RefCell::default();
}

pub fn content() -> Option<Rc<Content>> {
    SHOWN.with(|shown| shown.borrow().content.clone())
}

pub fn language() -> Language {
    SHOWN.with(|shown| shown.borrow().language)
}

/// Runs `f` with the content's pages, if there are any yet.
pub fn with_library<T>(f: impl FnOnce(Option<&Library>, Language) -> T) -> T {
    f(content().as_deref().map(|c| &c.library), language())
}

/// The title of a page. That of a deck or guide is its name.
pub fn title(route: &Route) -> String {
    let title = || with_library(|library, language| route.title(library, language));
    let named = crate::decks::name_of(route).or_else(|| crate::guides::name_of(route));
    let named = named.or_else(|| crate::hero_builds::name_of(route));
    let named = named.or_else(|| crate::online::name_of(route));
    named.unwrap_or_else(title)
}

/// Asks every page to read its content again.
pub fn show_again(ui: &AppWindow) {
    let global = ui.global::<Companion>();
    global.set_revision(global.get_revision().wrapping_add(1));
    crate::overlay::show_again();
}

pub fn set_language(ui: &AppWindow, language: Language) {
    SHOWN.with(|shown| shown.borrow_mut().language = language);
    let state = ui.global::<Companion>().get_state();
    show_state(ui, state, true);
    show_again(ui);
}

/// Sets the state of the content, and says it in the status bar.
fn show_state(ui: &AppWindow, state: ContentState, fresh: bool) {
    let say = |english: &str, portuguese: &str| language().pick(english, portuguese).to_owned();
    let version = content().map(|c| c.library.version.clone());
    let (text, icon) = match (state, version) {
        (ContentState::Ready, Some(version)) if fresh => (
            say("Version {}, up to date", "Versão {}, atualizada").replace("{}", &version),
            "circle-check",
        ),
        (ContentState::Ready, Some(version)) => (
            say("Version {}, no connection", "Versão {}, sem conexão").replace("{}", &version),
            "server-off",
        ),
        (ContentState::Closed, _) => (
            say(
                "The database isn't open yet",
                "O banco de dados ainda não abriu",
            ),
            "lock",
        ),
        (ContentState::Missing, _) => (say("No connection", "Sem conexão"), "server-off"),
        _ => (
            say(
                "Getting the game's content…",
                "Baixando o conteúdo do jogo…",
            ),
            "download",
        ),
    };
    let global = ui.global::<Companion>();
    global.set_state(state);
    global.set_status(text.into());
    global.set_status_icon(icon.into());
}

/// Shows the kept content at once, then looks for a newer one now and every ten minutes. `arrived` runs after new content is
/// shown: titles come from it.
pub fn start(ui: &AppWindow, store: Store, arrived: impl Fn() + 'static) {
    let store = Arc::new(store);
    let (wake, woken) = mpsc::channel();
    let kept = store.load().map(Rc::new);
    let state = match kept {
        Some(_) => ContentState::Ready,
        None => ContentState::Loading,
    };
    SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        shown.content = kept;
        shown.store = Some(store.clone());
        shown.wake = Some(wake);
    });
    show_state(ui, state, true);
    wire(ui);

    thread_local! {
        static ARRIVED: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    }
    ARRIVED.with(|cell| *cell.borrow_mut() = Some(Box::new(arrived)));
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        loop {
            let update = store.refresh();
            if let Update::Failed(reason) = &update {
                rimelight_platform::log_line(&format!("the game's content: {reason}"));
            }
            let shown = weak.upgrade_in_event_loop(move |ui| {
                if take(&ui, update) {
                    ARRIVED.with(|cell| {
                        if let Some(arrived) = &*cell.borrow() {
                            arrived();
                        }
                    });
                }
            });
            let waited = woken.recv_timeout(LOOK_AGAIN);
            if shown.is_err() || waited == Err(mpsc::RecvTimeoutError::Disconnected) {
                return;
            }
        }
    });
}

/// Shows what a look at the server gave. Returns whether the content is another one.
fn take(ui: &AppWindow, update: Update) -> bool {
    let had = content().is_some();
    match update {
        Update::New(content) => {
            SHOWN.with(|shown| {
                let mut shown = shown.borrow_mut();
                shown.content = Some(Rc::new(*content));
                shown.pictures.clear();
            });
            show_state(ui, ContentState::Ready, true);
            show_again(ui);
            return true;
        }
        Update::Same => show_state(ui, ContentState::Ready, true),
        // What was public before stays readable.
        Update::Closed | Update::Failed(_) if had => show_state(ui, ContentState::Ready, false),
        Update::Closed => show_state(ui, ContentState::Closed, false),
        Update::Failed(_) => show_state(ui, ContentState::Missing, false),
    }
    false
}

/// The picture with this hash. One that isn't here yet is fetched, and the pages are drawn again when it is.
fn picture(weak: &slint::Weak<AppWindow>, hash: &str) -> Image {
    let store = SHOWN.with(|shown| {
        let mut shown = shown.borrow_mut();
        match shown.pictures.get(hash) {
            Some(picture) => Err(picture.clone().unwrap_or_default()),
            None => {
                shown.pictures.insert(hash.to_owned(), None);
                Ok(shown.store.clone())
            }
        }
    });
    let store = match store {
        Err(picture) => return picture,
        Ok(None) => return Image::default(),
        Ok(Some(store)) => store,
    };
    let (weak, hash) = (weak.clone(), hash.to_owned());
    std::thread::spawn(move || {
        let bytes = store.picture(&hash);
        match bytes.and_then(|bytes| rimelight_picture::load_bytes(&bytes)) {
            Err(reason) => rimelight_platform::log_line(&format!("picture {hash}: {reason}")),
            Ok(picture) => {
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    let image = image_of(&picture);
                    SHOWN.with(|s| s.borrow_mut().pictures.insert(hash, Some(image)));
                    show_again(&ui);
                });
            }
        }
    });
    Image::default()
}

pub fn image_of(picture: &rimelight_picture::Picture) -> Image {
    let pixels = slint::SharedPixelBuffer::clone_from_slice(&picture.rgba, picture.w, picture.h);
    Image::from_rgba8(pixels)
}

fn wire(ui: &AppWindow) {
    let global = ui.global::<Companion>();
    global.on_kind_of(|route| kind_of(&route).into());
    global.on_newest(|_| ask(newest));
    global.on_lists(|route, _| model(ask(|c, l| lists(c, l, &route))));
    global.on_tales(|_| model(tales(language())));
    global.on_list(|route, column, descending, _| {
        ask(|c, l| list(c, l, &route, &column, descending))
    });
    let weak = ui.as_weak();
    global.on_record(move |route, id, _| {
        let address = match id.is_empty() {
            true => match Route::parse(&route) {
                Some(Route::Page(address)) => address,
                _ => return RecordView::default(),
            },
            false => id.to_string(),
        };
        ask(|c, l| record(c, l, &address, &|hash| picture(&weak, hash)))
    });
    global.on_versions(|route, _| model(ask(|c, l| versions(c, l, &route))));
    global.on_version(|route, _| ask(|c, l| version(c, l, &route)));
    global.on_retry(|| {
        SHOWN.with(|shown| {
            if let Some(wake) = &shown.borrow().wake {
                let _ = wake.send(());
            }
        });
    });
}

/// Answers from the content, or with nothing when there is none.
pub fn ask<T: Default>(answer: impl FnOnce(&Content, Language) -> T) -> T {
    content().map_or_else(T::default, |content| answer(&content, language()))
}

pub fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn kind_of(route: &str) -> &'static str {
    match Route::parse(route) {
        Some(Route::Home) => "home",
        Some(Route::Database(_)) => "lists",
        Some(Route::List(_)) => "list",
        Some(Route::Page(_)) => "record",
        Some(Route::Notes(_)) => "notes",
        Some(Route::Version(..)) => "version",
        Some(Route::Builds) => "builds",
        Some(Route::Build(_) | Route::Guide(..)) => "build",
        Some(Route::Guides(_)) => "guides",
        Some(Route::MyGuide(..)) => "guide",
        Some(Route::Author(..)) => "author",
        Some(Route::Account) => "account",
        Some(Route::Overlays) => "overlays",
        Some(Route::MyDecks) => "decks",
        Some(Route::Deck(_)) => "deck",
        Some(Route::HeroBuilds) => "hero-builds",
        Some(Route::HeroBuild(_)) => "hero-build",
        Some(Route::Later(_)) => "later",
        None => "",
    }
}

fn count(n: usize, language: Language, one: (&str, &str), many: (&str, &str)) -> SharedString {
    let (english, portuguese) = if n == 1 { one } else { many };
    format!("{n} {}", language.pick(english, portuguese)).into()
}

fn lists(content: &Content, language: Language, route: &str) -> Vec<LinkRow> {
    let area = match Route::parse(route) {
        Some(Route::Database(area)) => Some(area),
        _ => None,
    };
    let lists = content.library.lists(language).iter();
    lists
        .filter(|list| area.is_none_or(|area| Area::of_kind(&list.kind) == area))
        .filter_map(|list| {
            let pages = list.pages.iter().filter(|page| !page.retired).count();
            (pages > 0).then(|| LinkRow {
                label: list.plural.as_str().into(),
                detail: count(pages, language, ("page", "página"), ("pages", "páginas")),
                icon: kind_icon(&list.kind).into(),
                route: Route::List(list.address.clone()).path().into(),
            })
        })
        .collect()
}

fn tales(language: Language) -> Vec<LinkRow> {
    let tales = Area::ALL.into_iter().filter(|area| *area != Area::Home);
    tales
        .map(|area| LinkRow {
            label: area.title(language).into(),
            detail: match area.is_open() {
                true => {
                    let rows = side_bar(area, language);
                    let rows: Vec<String> = rows.into_iter().map(|row| row.label).collect();
                    rows.join(", ").into()
                }
                false => language.pick("Coming later", "Em breve").into(),
            },
            icon: area.icon().into(),
            route: area.first(language).path().into(),
        })
        .collect()
}

/// The text with its long numbers in groups of three: `1,000,000`.
pub fn grouped(text: &str, language: Language) -> String {
    let group = |word: &str| -> String {
        if word.len() < 5 || !word.bytes().all(|b| b.is_ascii_digit()) {
            return word.to_owned();
        }
        let mut out = String::new();
        for (at, digit) in word.chars().enumerate() {
            if at > 0 && (word.len() - at).is_multiple_of(3) {
                out.push_str(language.pick(",", "."));
            }
            out.push(digit);
        }
        out
    };
    let words: Vec<String> = text.split(' ').map(group).collect();
    words.join(" ")
}

/// Numbers in the order of their size, and before words. `1,200 gold` is a number.
fn order(a: &str, b: &str) -> Ordering {
    let number = |text: &str| -> Option<f64> {
        let fits = |c: &char| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+');
        let digits: String = text.chars().take_while(fits).collect();
        digits.replace([',', '+'], "").parse().ok()
    };
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => companion_core::pack::fold(a).cmp(&companion_core::pack::fold(b)),
    }
}

fn list(
    content: &Content,
    language: Language,
    route: &str,
    column: &str,
    descending: bool,
) -> ListData {
    let Some(Route::List(address)) = Route::parse(route) else {
        return ListData::default();
    };
    let Some(list) = content.library.list(language, &address) else {
        return ListData::default();
    };
    let labels = list.columns(COLUMNS);
    let row = |page: &Page| -> Vec<String> {
        let facts = labels.iter().map(|l| page.fact(l).unwrap_or_default());
        std::iter::once(page.name.clone()).chain(facts).collect()
    };
    let pages = list.pages.iter().filter(|page| !page.retired);
    let mut rows: Vec<(&Page, Vec<String>)> = pages.map(|page| (page, row(page))).collect();
    if let Ok(at) = column.parse::<usize>() {
        rows.sort_by(|(_, a), (_, b)| {
            let (a, b) = (a.get(at), b.get(at));
            let empty = |cell: Option<&String>| cell.is_none_or(String::is_empty);
            // Rows without this fact stay last either way.
            empty(a).cmp(&empty(b)).then_with(|| {
                let found = order(a.map_or("", |t| t), b.map_or("", |t| t));
                if descending { found.reverse() } else { found }
            })
        });
    }
    let name = language.pick("Name", "Nome").to_owned();
    let headers = std::iter::once(&name).chain(&labels).enumerate();
    let columns = headers.map(|(at, label)| TableColumn {
        id: at.to_string().into(),
        header: label.as_str().into(),
        sortable: true,
        ..Default::default()
    });
    let icon = kind_icon(&list.kind);
    let rows = rows.into_iter().map(|(page, cells)| TableDataRow {
        id: page.address.as_str().into(),
        cells: model(
            cells
                .iter()
                .map(|cell| grouped(cell, language).into())
                .collect(),
        ),
        icon: icon.into(),
        ..Default::default()
    });
    ListData {
        known: true,
        columns: model(columns.collect()),
        rows: model(rows.collect()),
    }
}

/// Markdown as Slint draws it. Text that isn't valid Markdown shows as it is.
pub fn styled(markdown: &str) -> StyledText {
    StyledText::from_markdown(markdown).unwrap_or_else(|_| StyledText::from_plain_text(markdown))
}

fn text_row(block: Block) -> TextRow {
    let row = |kind: &str, words: &str, depth: usize| TextRow {
        kind: kind.into(),
        words: styled(words),
        depth: depth as i32,
        ..Default::default()
    };
    match block {
        Block::Heading { text, depth } => row("heading", &format!("**{text}**"), depth),
        Block::Text(text) => row("text", &text, 0),
        Block::Item { text, depth } => row("item", &text, depth),
        Block::Quote(text) => row("quote", &text, 0),
        Block::Divider => row("divider", "", 0),
        Block::Code(text) => TextRow {
            code: text.into(),
            ..row("code", "", 0)
        },
    }
}

fn record(
    content: &Content,
    language: Language,
    address: &str,
    picture: &dyn Fn(&str) -> Image,
) -> RecordView {
    let Some(hit) = content.library.page(language, address) else {
        return RecordView::default();
    };
    let page = hit.page;
    let groups = page.sections.iter().filter(|s| !s.facts.is_empty());
    let groups = groups.map(|section| FactGroup {
        name: section.name.as_str().into(),
        facts: model(
            section
                .facts
                .iter()
                .map(|(label, words)| FactRow {
                    label: label.as_str().into(),
                    words: styled(&grouped(&markdown(words), language)),
                })
                .collect(),
        ),
    });
    let area = Area::of_kind(&hit.list.kind);
    let changes = content.notes.iter().filter(|notes| !notes.release.first);
    let changes = changes.flat_map(|notes| {
        let mine = notes.changes(language).into_iter();
        let mine = mine.filter(|change| change.id == page.id);
        mine.flat_map(|change| {
            let mut rows = change_rows(content, &change, language);
            for row in &mut rows {
                row.name = version_name(&notes.release, language);
                row.icon = "scroll-text".into();
                row.route = Route::Version(area, notes.release.version.clone())
                    .path()
                    .into();
            }
            rows
        })
        .collect::<Vec<_>>()
    });
    RecordView {
        known: true,
        name: page.name.as_str().into(),
        kind: hit.list.label.as_str().into(),
        icon: kind_icon(&hit.list.kind).into(),
        route: Route::Page(page.address.clone()).path().into(),
        retired: page.retired,
        intro: page.intro.join("\n\n").into(),
        picture: page.image.as_deref().map(picture).unwrap_or_default(),
        groups: model(groups.collect()),
        text: model(page.blocks().into_iter().map(text_row).collect()),
        changes: model(changes.collect()),
    }
}

pub fn version_name(release: &Release, language: Language) -> SharedString {
    format!("{} {}", language.pick("Version", "Versão"), release.version).into()
}

/// `24 December 2026`.
fn date(release: &Release, language: Language) -> SharedString {
    const MONTHS: [(&str, &str); 12] = [
        ("January", "janeiro"),
        ("February", "fevereiro"),
        ("March", "março"),
        ("April", "abril"),
        ("May", "maio"),
        ("June", "junho"),
        ("July", "julho"),
        ("August", "agosto"),
        ("September", "setembro"),
        ("October", "outubro"),
        ("November", "novembro"),
        ("December", "dezembro"),
    ];
    let Some((year, month, day)) = release.day() else {
        return SharedString::default();
    };
    let Some((english, portuguese)) = MONTHS.get((month as usize).wrapping_sub(1)) else {
        return SharedString::default();
    };
    match language {
        Language::English => format!("{day} {english} {year}").into(),
        Language::Portuguese => format!("{day} de {portuguese} de {year}").into(),
    }
}

/// The type of the record that changed. Its list is known as long as the type has pages.
fn kind_of_change<'a>(content: &'a Content, change: &Change<'_>) -> &'a str {
    let list = change.address.split('/').next().unwrap_or_default();
    let list = content.library.list(Language::English, list);
    list.map_or("", |list| &list.kind)
}

/// The rows of one change: one for each fact that is different, or one that says what happened.
fn change_rows(content: &Content, change: &Change<'_>, language: Language) -> Vec<ChangeRow> {
    let row = |detail: &str, mark: &str| ChangeRow {
        name: change.name.as_str().into(),
        detail: detail.into(),
        icon: kind_icon(kind_of_change(content, change)).into(),
        route: Route::Page(change.address.to_owned()).path().into(),
        mark: mark.into(),
        ..Default::default()
    };
    match change.kind {
        Kind::New => vec![row("", "new")],
        Kind::Retired => vec![row("", "retired")],
        Kind::Returned => vec![row("", "returned")],
        Kind::Changed => {
            let facts = change.facts.iter().map(|fact| {
                let nothing = language.pick("none", "nenhum");
                let before = fact.before.as_deref().unwrap_or(nothing);
                let after = fact.after.as_deref().unwrap_or(nothing);
                ChangeRow {
                    long: before.chars().count() + after.chars().count() > LONG,
                    before: grouped(before, language).into(),
                    after: grouped(after, language).into(),
                    ..row(
                        &fact.label,
                        match fact.verdict {
                            Some(Verdict::Buff) => "buff",
                            Some(Verdict::Nerf) => "nerf",
                            None => "changed",
                        },
                    )
                }
            });
            let mut rows: Vec<ChangeRow> = facts.collect();
            if change.text || rows.is_empty() {
                let text = language.pick("Its text or picture", "O texto ou a imagem");
                rows.push(row(text, "changed"));
            }
            rows
        }
    }
}

/// The changes of a version that belong to an area. Home has all of them.
fn changes_in<'a>(
    content: &Content,
    notes: &'a Notes,
    area: Area,
    language: Language,
) -> Vec<Change<'a>> {
    let mut changes = notes.changes(language);
    changes.retain(|change| {
        area == Area::Home || Area::of_kind(kind_of_change(content, change)) == area
    });
    changes
}

/// A version as an area sees it, with at most `most` of its rows.
fn version_view(
    content: &Content,
    language: Language,
    notes: &Notes,
    area: Area,
    most: usize,
) -> VersionView {
    let release = &notes.release;
    let mut view = VersionView {
        known: true,
        version: release.version.as_str().into(),
        route: Route::Version(area, release.version.clone()).path().into(),
        date: date(release, language),
        intro: release.intro(language).into(),
        first: release.first,
        ..Default::default()
    };
    // The first version is the whole game. Its records aren't changes.
    if release.first {
        return view;
    }
    let mut groups: Vec<(SharedString, Vec<ChangeRow>)> = Vec::new();
    let mut shown = 0;
    for change in changes_in(content, notes, area, language) {
        let list = change.address.split('/').next().unwrap_or_default();
        let list = content.library.list(language, list);
        let name: SharedString = list.map_or(change.of, |list| &list.plural).into();
        for row in change_rows(content, &change, language) {
            match row.mark.as_str() {
                "buff" => view.buffs += 1,
                "nerf" => view.nerfs += 1,
                _ => view.others += 1,
            }
            if shown == most {
                continue;
            }
            shown += 1;
            match groups.iter_mut().find(|(group, _)| *group == name) {
                Some((_, rows)) => rows.push(row),
                None => groups.push((name.clone(), vec![row])),
            }
        }
    }
    let groups = groups.into_iter().map(|(name, rows)| ChangeGroup {
        name,
        rows: model(rows),
    });
    view.groups = model(groups.collect());
    view
}

fn newest(content: &Content, language: Language) -> VersionView {
    content.notes.first().map_or_else(Default::default, |n| {
        version_view(content, language, n, Area::Home, HOME_CHANGES)
    })
}

/// The notes with something in them for an area, newest first.
fn notes_of(content: &Content, area: Area, language: Language) -> Vec<&Notes> {
    let notes = content.notes.iter();
    notes
        .filter(|n| {
            area == Area::Home
                || n.release.first
                || !changes_in(content, n, area, language).is_empty()
        })
        .collect()
}

fn versions(content: &Content, language: Language, route: &str) -> Vec<VersionView> {
    let Some(Route::Notes(area)) = Route::parse(route) else {
        return Vec::new();
    };
    let notes = notes_of(content, area, language).into_iter();
    notes
        .map(|notes| version_view(content, language, notes, area, 0))
        .collect()
}

fn version(content: &Content, language: Language, route: &str) -> VersionView {
    let Some(Route::Version(area, version)) = Route::parse(route) else {
        return VersionView::default();
    };
    let Some(at) = content
        .notes
        .iter()
        .position(|n| n.release.version == version)
    else {
        return VersionView::default();
    };
    let after = &content.notes[at + 1..];
    let older = notes_of(content, area, language).into_iter();
    let older = older.filter(|n| after.iter().any(|a| a.release.version == n.release.version));
    let older = older.take(OLDER).map(|notes| LinkRow {
        label: version_name(&notes.release, language),
        route: Route::Version(area, notes.release.version.clone())
            .path()
            .into(),
        ..Default::default()
    });
    VersionView {
        older: model(older.collect()),
        ..version_view(content, language, &content.notes[at], area, usize::MAX)
    }
}

/// A result of the search: its name, what it is, its icon and its route.
pub struct Found {
    pub name: String,
    pub detail: String,
    pub icon: &'static str,
    pub route: String,
}

/// The pages of the database a search finds.
pub fn search(query: &str, most: usize) -> Vec<Found> {
    ask(|content, language| {
        let hits = content.library.search(language, query, most).into_iter();
        hits.map(|hit| {
            let fact = hit.page.facts().next();
            let fact = fact.map(|(label, words)| format!(", {label}: {}", plain(words)));
            Found {
                name: hit.page.name.clone(),
                detail: format!("{}{}", hit.list.label, fact.unwrap_or_default()),
                icon: kind_icon(&hit.list.kind),
                route: Route::Page(hit.page.address.clone()).path(),
            }
        })
        .collect()
    })
}

#[cfg(test)]
mod tests {
    use slint::Model as _;

    use super::*;

    const PACK: &str = r#"{ "format": 1, "wiki": { "en": [
        { "type": "Item", "label": "Item", "plural": "Items", "address": "items", "pages": [
            { "id": "pear", "name": "Pear", "address": "items/pear", "intro": [], "image": null,
              "sections": [{ "name": "Shop", "facts": [["Price", ["1,200 gold"]]] }] },
            { "id": "apple", "name": "Apple", "address": "items/apple", "intro": ["Red."], "image": null,
              "sections": [{ "name": "Shop", "facts": [["Price", ["90 gold"]]] }] },
            { "id": "old", "name": "Old", "address": "items/old", "intro": [], "image": null,
              "sections": [], "retired": true } ] },
        { "type": "Card", "label": "Card", "plural": "Cards", "address": "cards", "pages": [
            { "id": "ace", "name": "Ace", "address": "cards/ace", "intro": [], "image": null, "sections": [] } ] }
    ] } }"#;

    fn notes(version: &str, first: bool) -> Notes {
        let text = format!(
            r#"{{ "version": "{version}", "date": "2026-12-24T10:00:00Z", "first": {first}, "text": {{}},
            "changes": [
              {{ "id": "apple", "type": "A thing", "address": "items/apple", "en": {{ "name": "Apple", "kind": "changed",
                 "facts": [["Price", "80 gold", "90 gold", "worse"]] }} }},
              {{ "id": "ace", "type": "Card", "address": "cards/ace", "en": {{ "name": "Ace", "kind": "new" }} }} ] }}"#
        );
        Notes::read(text.as_bytes()).expect("the notes")
    }

    fn sample() -> Content {
        Content {
            library: Library::read(PACK.as_bytes(), "1.1.0").expect("a pack"),
            notes: vec![notes("1.1.0", false), notes("1.0.0", true)],
        }
    }

    #[test]
    fn a_list_sorts_numbers_by_size_and_leaves_out_what_is_gone() {
        let content = sample();
        let names = |column: &str, descending| -> Vec<String> {
            let data = list(&content, Language::English, "/db/items", column, descending);
            data.rows.iter().map(|row| row.id.to_string()).collect()
        };
        assert_eq!(names("1", false), ["items/apple", "items/pear"]);
        assert_eq!(names("1", true), ["items/pear", "items/apple"]);
        assert_eq!(names("", false), ["items/pear", "items/apple"]);
        assert!(!list(&content, Language::English, "/db/none", "", false).known);
    }

    #[test]
    fn long_numbers_are_in_groups_of_three() {
        let english = |text| grouped(text, Language::English);
        assert_eq!(english("1000000000"), "1,000,000,000");
        assert_eq!(english("15000 gold, 9000"), "15,000 gold, 9000");
        assert_eq!(english("0.4.2"), "0.4.2");
        assert_eq!(grouped("12345", Language::Portuguese), "12.345");
    }

    #[test]
    fn a_tale_sees_only_its_own_changes() {
        let content = sample();
        let see = |route: &str| version(&content, Language::English, route);
        let all = see("/notes/1.1.0");
        assert_eq!((all.buffs, all.nerfs, all.others), (0, 1, 1));
        assert_eq!(all.older.row_count(), 1);
        let cards = see("/tale-c/notes/1.1.0");
        assert_eq!(
            (cards.nerfs, cards.others, cards.groups.row_count()),
            (0, 1, 1)
        );
        let first = see("/notes/1.0.0");
        assert!(first.first && first.groups.row_count() == 0);
        assert!(!see("/notes/9.9.9").known);
    }

    #[test]
    fn a_page_has_its_own_changes() {
        let content = sample();
        let view = record(&content, Language::English, "items/apple", &|_| {
            Image::default()
        });
        let changes: Vec<ChangeRow> = view.changes.iter().collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].name, "Version 1.1.0");
        assert_eq!(changes[0].mark, "nerf");
        assert_eq!(view.groups.row_count(), 1);
    }

    #[test]
    fn text_that_looks_like_markdown_is_shown_as_it_is() {
        assert_eq!(
            styled(&companion_core::pack::escape("a*b*")),
            StyledText::from_plain_text("a*b*")
        );
    }
}
