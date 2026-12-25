//! The website behind the pages of the account and of the decks and guides that players share (ui/online.slint, ui/builds.slint). An answer is
//! kept a while. A page asks for it each time it is drawn: the first time a worker thread fetches it, and the page is drawn again
//! when it is here. After a change every answer is old, and still shown until the new one comes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use companion_core::Language;
use companion_core::decks::{Deck, Difference, Shared, Snapshot};
use companion_core::guides::{self as core_guides, Guide};
use companion_core::nav::{Area, Route};
use companion_core::news::{Item, News, What};
use companion_core::online::{self, Author, Build, Me, Mine, Online as Website, Problem, Search};
use companion_core::pack::fold;
use companion_core::store::Content;
use ehttp::Method;
use rimelight_ui_kit::toast::{Tone, announce};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use slint::{ComponentHandle as _, SharedString, Timer, TimerMode};

use crate::generated::{
    AccountView, AppWindow, AuthorView, BuildView, Builds, BuildsView, Companion, KnownRow,
    NotificationRow, Online, OriginalView, SelectItem, ShareView, Shell, TableDataRow,
};
use crate::pages::{ask, language, model, show_again};
use crate::{decks, guides};

/// How long an answer is good for.
const GOOD_FOR: Duration = Duration::from_secs(120);
/// How often the app looks for something new.
const LOOK_AGAIN: Duration = Duration::from_secs(600);
/// The most notices Windows shows for one look.
const AT_ONCE: usize = 3;
/// The id Windows knows the app by.
pub const APP_ID: &str = "velopack.RimelightCompanion";
/// How many decks the website gives at once.
const PAGE: usize = 30;
/// The tags in the order the page of a deck shows them.
const TAGS: [&str; 5] = ["beginner", "budget", "fast", "slow", "fun"];

/// An answer of the website, as it came, or the word for what went wrong.
type Answer = Result<Rc<[u8]>, String>;

#[derive(Default)]
struct Kept {
    answer: Option<Answer>,
    /// When it was asked for. `None` when it has to be asked for again.
    asked: Option<Instant>,
    busy: bool,
    /// Goes up when it gets old, so an answer from before a change isn't taken for a new one.
    turn: u32,
}

struct State {
    site: Arc<Website>,
    kept: HashMap<String, Kept>,
    /// Set while the player signs in in the browser. It stops the wait.
    stop: Option<Arc<AtomicBool>>,
    window: slint::Weak<AppWindow>,
    /// Runs when the name of a deck is known or another one.
    renamed: Rc<dyn Fn()>,
    news: News,
    /// Whether Windows shows what is new too.
    notices: bool,
    _timer: Timer,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

/// The website, for a worker thread.
pub fn site() -> Option<Arc<Website>> {
    with(|state| state.site.clone())
}

/// A shared deck or guide, once it is known.
pub fn shared(address: &str) -> Option<Build> {
    match look::<Build>(&online::build(address)) {
        Look::Got(build) => Some(build),
        _ => None,
    }
}

/// The page of a shared deck, or of a guide of `tale`.
fn page_of(address: &str, tale: Option<&str>) -> Route {
    match tale {
        Some(tale) => Route::Guide(guides::tale(tale), address.to_owned()),
        None => Route::Build(address.to_owned()),
    }
}

/// What there is of an answer.
enum Look<T> {
    Loading,
    Got(T),
    Wrong(String),
}

impl<T> Look<T> {
    /// The word for the page: `loading`, `ready`, or what went wrong.
    fn state(&self) -> SharedString {
        match self {
            Self::Loading => "loading".into(),
            Self::Got(_) => "ready".into(),
            Self::Wrong(code) => code.as_str().into(),
        }
    }
}

fn read<T: DeserializeOwned>(answer: Option<Answer>) -> Look<T> {
    match answer {
        None => Look::Loading,
        Some(Err(code)) => Look::Wrong(code),
        Some(Ok(bytes)) => online::read(&bytes).map_or_else(|e| Look::Wrong(e.0), Look::Got),
    }
}

/// The answer to `path`. One that isn't here, or is old, is asked for.
fn look<T: DeserializeOwned>(path: &str) -> Look<T> {
    let answer = with(|state| {
        let kept = state.kept.entry(path.to_owned()).or_default();
        let old = kept.asked.is_none_or(|asked| asked.elapsed() > GOOD_FOR);
        if old && !kept.busy {
            kept.busy = true;
            kept.asked = Some(Instant::now());
            let (site, window) = (state.site.clone(), state.window.clone());
            let (path, turn) = (path.to_owned(), kept.turn);
            std::thread::spawn(move || {
                let answer = site.get(&path);
                let _ = window.upgrade_in_event_loop(move |ui| arrive(&ui, &path, turn, answer));
            });
        }
        kept.answer.clone()
    });
    read(answer.flatten())
}

/// Keeps an answer and shows it.
fn arrive(ui: &AppWindow, path: &str, turn: u32, answer: Result<Vec<u8>, Problem>) {
    let renamed = with(|state| {
        let kept = state.kept.get_mut(path).filter(|kept| kept.turn == turn)?;
        kept.busy = false;
        let answer = answer.map(Rc::from).map_err(|problem| problem.0);
        // What was here stays readable without a connection.
        let passing = matches!(&answer, Err(code) if code == "offline" || code == "failed");
        if !(passing && matches!(kept.answer, Some(Ok(_)))) {
            kept.answer = Some(answer);
        }
        Some(state.renamed.clone())
    });
    if let Some(renamed) = renamed.flatten() {
        if path == online::mine() {
            take_news(ui);
        }
        show_again(ui);
        renamed();
    }
}

/// Asks for what belongs to the player, so `take_news` can compare it.
fn look_for_news() {
    let signed_in = with(|state| {
        if let Some(kept) = state.kept.get_mut(&online::mine()) {
            kept.asked = None;
        }
        state.site.signed_in()
    });
    if signed_in == Some(true) {
        look::<Mine>(&online::mine());
    }
}

/// Puts what is new since the last look in the bell, and shows it in Windows.
fn take_news(ui: &AppWindow) {
    let answer = with(|state| state.kept.get(&online::mine())?.answer.clone()).flatten();
    let Look::Got(mine) = read::<Mine>(answer) else {
        return;
    };
    let fresh = with(|state| (state.news.look(&mine, seconds()), state.notices));
    show_news(ui);
    let Some((fresh, true)) = fresh else { return };
    let language = language();
    for item in fresh.iter().take(AT_ONCE) {
        let (title, body) = telling(item, language);
        let notice = rimelight_platform::OsNotification {
            id: item.address.clone(),
            title,
            body,
        };
        let (window, address) = (ui.as_weak(), item.address.clone());
        let clicked = move || {
            let _ = window.upgrade_in_event_loop(move |ui| {
                #[cfg(windows)]
                rimelight_platform::focus_window(ui.window());
                open_news(&ui, &address);
            });
        };
        if let Err(reason) =
            rimelight_platform::show_notification(APP_ID, &notice, Box::new(clicked))
        {
            rimelight_platform::log_line(&format!("a notice was not shown: {reason}"));
        }
    }
}

fn seconds() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

/// A notice's title and the line under it.
fn telling(item: &Item, language: Language) -> (String, String) {
    let author = item.author.as_deref();
    let author = author.unwrap_or(language.pick("Former player", "Ex-jogador"));
    let guide = item.guide.is_some();
    let (title, body) = match item.what {
        What::Changed if guide => (
            language.pick("A guide you follow changed", "Um guia que você segue mudou"),
            language.pick("{} by {author}", "{}, de {author}"),
        ),
        What::New if guide => (
            language.pick("New guide by {author}", "Novo guia de {author}"),
            "{}",
        ),
        What::Removed if guide => (
            language.pick("Staff removed your guide", "A equipe removeu seu guia"),
            language.pick("{}. Open it to read why", "{}. Abra para ler o motivo"),
        ),
        What::Changed => (
            language.pick(
                "A deck you follow changed",
                "Um baralho que você segue mudou",
            ),
            language.pick("{} by {author}", "{}, de {author}"),
        ),
        What::New => (
            language.pick("New deck by {author}", "Novo baralho de {author}"),
            "{}",
        ),
        What::Removed => (
            language.pick("Staff removed your deck", "A equipe removeu seu baralho"),
            language.pick("{}. Open it to read why", "{}. Abra para ler o motivo"),
        ),
    };
    let fill = |text: &str| text.replace("{author}", author).replace("{}", &item.name);
    (fill(title), fill(body))
}

/// How long ago something was.
fn ago(seconds: u64, language: Language) -> String {
    let (count, unit) = match seconds / 60 {
        0 => return language.pick("now", "agora").to_owned(),
        minutes @ 1..60 => (minutes, "min"),
        minutes @ 60..1440 => (minutes / 60, "h"),
        minutes => (minutes / 1440, "d"),
    };
    format!("{count} {unit}")
}

/// Fills the bell.
fn show_news(ui: &AppWindow) {
    let (now, language) = (seconds(), language());
    let row = |item: &Item| {
        let (title, body) = telling(item, language);
        NotificationRow {
            id: item.address.as_str().into(),
            title: title.into(),
            body: body.into(),
            time: ago(now.saturating_sub(item.at), language).into(),
            route: page_of(&item.address, item.guide.as_deref()).path().into(),
            unread: item.unread,
        }
    };
    let rows = with(|state| state.news.items().iter().map(row).collect::<Vec<_>>());
    let rows = rows.unwrap_or_default();
    let unread = rows.iter().filter(|row| row.unread).count();
    let shell = ui.global::<Shell>();
    shell.set_notification_count(i32::try_from(unread).unwrap_or(i32::MAX));
    shell.set_notifications(model(rows));
}

/// Opens the deck or guide a notice is about.
fn open_news(ui: &AppWindow, address: &str) {
    let tale = with(|state| {
        state.news.read(address);
        // What is kept may be from before the change.
        if let Some(kept) = state.kept.get_mut(&online::build(address)) {
            kept.asked = None;
        }
        let items = state.news.items().iter();
        items
            .clone()
            .find(|item| item.address == address)?
            .guide
            .clone()
    });
    show_news(ui);
    open(ui, &page_of(address, tale.flatten().as_deref()));
}

fn wire_news(ui: &AppWindow) {
    let shell = ui.global::<Shell>();
    let window = ui.as_weak();
    let on = move |f: fn(&AppWindow, &str)| {
        let window = window.clone();
        move |id: &str| {
            if let Some(ui) = window.upgrade() {
                f(&ui, id);
            }
        }
    };
    // The times are as of when it is opened.
    let clicked = on(|ui, _| show_news(ui));
    shell.on_notifications_clicked(move || clicked(""));
    let opened = on(open_news);
    shell.on_notification_opened(move |id, _| opened(&id));
    let dismissed = on(|ui, id| {
        with(|state| state.news.dismiss(id));
        show_news(ui);
    });
    shell.on_notification_dismissed(move |id| dismissed(&id));
    let all = on(|ui, _| {
        with(|state| state.news.read_all());
        show_news(ui);
    });
    shell.on_notifications_read_all(move || all(""));
}

/// Whether Windows shows what is new.
pub fn set_notices(on: bool) {
    with(|state| state.notices = on);
}

/// Makes every answer old.
fn refresh(ui: &AppWindow) {
    with(|state| {
        for kept in state.kept.values_mut() {
            kept.asked = None;
            kept.busy = false;
            kept.turn += 1;
        }
    });
    show_again(ui);
}

/// Forgets every answer: they were for another player.
fn forget(ui: &AppWindow) {
    with(|state| {
        state.kept.clear();
        state.news.forget();
    });
    show_news(ui);
    look_for_news();
    show_again(ui);
}

/// The name of the shared deck or guide a route is about, once it is known.
pub fn name_of(route: &Route) -> Option<String> {
    let (Route::Build(address) | Route::Guide(_, address)) = route else {
        return None;
    };
    let answer = with(|state| state.kept.get(&online::build(address))?.answer.clone())?;
    match read::<Build>(answer) {
        Look::Got(build) => Some(build.name),
        _ => None,
    }
}

/// What to tell the player about a problem.
fn say(problem: &Problem, language: Language) -> &'static str {
    let (english, portuguese) = match problem.0.as_str() {
        "offline" => ("There is no connection", "Não há conexão"),
        "unauthorized" => ("Sign in first", "Entre primeiro"),
        "no_name" => (
            "Pick your public name first",
            "Escolha primeiro seu nome público",
        ),
        "name_taken" => (
            "Another player has this name",
            "Outro jogador já tem esse nome",
        ),
        "blocked" => (
            "Staff stopped you from sharing",
            "A equipe impediu você de compartilhar",
        ),
        "removed" => (
            "Staff removed this, so it can't be changed",
            "A equipe removeu isto, então não pode ser alterado",
        ),
        "too_many" => (
            "That's enough for today. Try again tomorrow",
            "Já chega por hoje. Tente de novo amanhã",
        ),
        "not_found" => ("It isn't on the website any more", "Não está mais no site"),
        "missing_picture" => (
            "A picture in it is missing. Take it out and put it in again",
            "Falta uma imagem. Retire-a e coloque de novo",
        ),
        "missing_deck" => (
            "A deck in it isn't shared any more",
            "Um baralho dele não está mais compartilhado",
        ),
        "invalid_field" => (
            "The website doesn't accept this. A deck's name can have 60 letters and its notes 8000",
            "O site não aceita isso. O nome de um baralho pode ter 60 letras e as anotações, 8000",
        ),
        "invalid_name" => (
            "A name has 3 to 24 letters and digits, and doesn't sound like staff",
            "Um nome tem de 3 a 24 letras e números, e não parece ser da equipe",
        ),
        "invalid_code" => (
            "Signing in took too long. Start again",
            "O login demorou demais. Comece de novo",
        ),
        _ => (
            "Something went wrong. Try again in a moment",
            "Algo deu errado. Tente de novo em instantes",
        ),
    };
    language.pick(english, portuguese)
}

/// Runs `work` on a worker thread, then `done` with what it gave, or says what went wrong.
fn act<T: Send + 'static>(
    ui: &AppWindow,
    work: impl FnOnce(&Website) -> Result<T, Problem> + Send + 'static,
    done: impl FnOnce(&AppWindow, T) + Send + 'static,
) {
    let Some(site) = with(|state| state.site.clone()) else {
        return;
    };
    ui.global::<Online>().set_busy(true);
    let window = ui.as_weak();
    std::thread::spawn(move || {
        let gave = work(&site);
        let _ = window.upgrade_in_event_loop(move |ui| {
            ui.global::<Online>().set_busy(false);
            match gave {
                Ok(gave) => done(&ui, gave),
                Err(problem) => {
                    announce(Tone::Danger, say(&problem, language()));
                    if problem.is("unauthorized") || problem.is("no_name") {
                        open(&ui, &Route::Account);
                    }
                }
            }
            refresh(&ui);
        });
    });
}

fn open(ui: &AppWindow, route: &Route) {
    ui.global::<Companion>().invoke_open(route.path().into());
}

/// Puts a follow, a vote or a block on something, or takes it off.
fn mark(ui: &AppWindow, path: String, on: bool) {
    let method = if on { Method::PUT } else { Method::DELETE };
    act(ui, move |site| site.send(method, &path, None), |_, _| {});
}

fn tag_label(tag: &str, language: Language) -> &str {
    match tag {
        "beginner" => language.pick("Beginners", "Iniciantes"),
        "budget" => language.pick("Few rare cards", "Poucas cartas raras"),
        "fast" => language.pick("Fast games", "Partidas rápidas"),
        "slow" => language.pick("Slow games", "Partidas lentas"),
        "fun" => language.pick("Just for fun", "Só por diversão"),
        other => other,
    }
}

fn tags(language: Language) -> Vec<SelectItem> {
    let tag = |tag: &str| SelectItem {
        value: tag.into(),
        label: tag_label(tag, language).into(),
        ..Default::default()
    };
    TAGS.into_iter().map(tag).collect()
}

/// `tags` with `tag` or without it, in the order of all tags, so the same tags are always the same text.
fn with_tag(tags: &str, tag: &str, on: bool) -> String {
    let kept = |t: &&str| match *t == tag {
        true => on,
        false => tags.split(' ').any(|had| had == *t),
    };
    let kept: Vec<&str> = TAGS.into_iter().filter(kept).collect();
    kept.join(" ")
}

/// Reads who is signed in and answers the pages. `folder` keeps what the bell shows. `renamed` runs when the name of a deck is
/// known.
pub fn start(ui: &AppWindow, server: &str, folder: &Path, renamed: impl Fn() + 'static) {
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, LOOK_AGAIN, look_for_news);
    let state = State {
        site: Arc::new(Website::new(server)),
        kept: HashMap::new(),
        stop: None,
        window: ui.as_weak(),
        renamed: Rc::new(renamed),
        news: News::load(folder),
        notices: true,
        _timer: timer,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(state));
    wire_account(ui);
    wire_builds(ui);
    wire_news(ui);
    show_news(ui);
    look_for_news();
}

fn wire_account(ui: &AppWindow) {
    let global = ui.global::<Online>();
    global.on_account(|_| account());
    global.on_authors(|_| model(authors()));
    global.on_tags(|_| model(tags(language())));
    global.on_has_tag(|tags, tag| tags.split(' ').any(|t| t == tag.as_str()));
    global.on_with_tag(|tags, tag, on| with_tag(&tags, &tag, on).into());
    let window = ui.as_weak();
    let on = move |f: fn(&AppWindow)| {
        let window = window.clone();
        move || {
            if let Some(ui) = window.upgrade() {
                f(&ui);
            }
        }
    };
    global.on_sign_in(on(sign_in));
    global.on_sign_out(on(|ui| {
        act(
            ui,
            |site| {
                site.sign_out();
                Ok(())
            },
            |ui, ()| forget(ui),
        );
    }));
    let window = ui.as_weak();
    global.on_delete_account(move |keep| {
        let Some(ui) = window.upgrade() else { return };
        let body = json!({ "builds": if keep { "keep" } else { "delete" } });
        let work = move |site: &Website| {
            site.send(Method::DELETE, online::ME, Some(&body))?;
            site.sign_out();
            Ok(())
        };
        act(&ui, work, |ui, ()| {
            decks::unshare_all(ui);
            guides::unshare_all(ui);
            forget(ui);
            let text = language().pick("Your account is deleted", "Sua conta foi excluída");
            announce(Tone::Success, text);
        });
    });
    global.on_retry(on(refresh));
    global.on_cancel(|| {
        with(|state| {
            if let Some(stop) = &state.stop {
                stop.store(true, Ordering::Relaxed);
            }
        });
    });
    let window = ui.as_weak();
    global.on_save_profile(move |name, about| {
        let Some(ui) = window.upgrade() else { return };
        let body = json!({ "name": name.trim(), "about": about.trim() });
        let work = move |site: &Website| {
            let saved = site.send(Method::PUT, online::PROFILE, Some(&body));
            saved.map_err(|problem| match problem.is("invalid_field") {
                true => Problem("invalid_name".to_owned()),
                false => problem,
            })
        };
        act(&ui, work, |_, _| {
            announce(Tone::Success, language().pick("Saved", "Salvo"));
        });
    });
    let window = ui.as_weak();
    global.on_forget(move |name, blocked| {
        if let Some(ui) = window.upgrade() {
            let mark_of = if blocked { "block" } else { "follow" };
            mark(&ui, format!("{}/{mark_of}", online::author(&name)), false);
        }
    });
    let window = ui.as_weak();
    global.on_share(move |route, visibility, tags| {
        if let Some(ui) = window.upgrade() {
            share(&ui, &route, &visibility, &tags);
        }
    });
    let window = ui.as_weak();
    global.on_stop_sharing(move |route| {
        if let Some(ui) = window.upgrade() {
            stop_sharing(&ui, &route);
        }
    });
    let window = ui.as_weak();
    global.on_copy_link(move |address| {
        if let Some(ui) = window.upgrade() {
            copy_link(&ui, &address);
        }
    });
}

/// Puts the website's link of a shared deck on the clipboard.
pub fn copy_link(ui: &AppWindow, address: &str) {
    if let Some(link) = with(|state| state.site.link(address)) {
        ui.invoke_copy_text(link.into());
        let text = language().pick("Link copied", "Link copiado");
        announce(Tone::Success, text);
    }
}

fn account() -> AccountView {
    let known = with(|state| (state.stop.is_some(), state.site.signed_in()));
    let (state, me) = match known {
        Some((true, _)) => ("waiting", Me::default()),
        Some((false, true)) => match look::<Me>(online::ME) {
            Look::Got(me) => ("in", me),
            Look::Loading => ("loading", Me::default()),
            Look::Wrong(code) if code == "unauthorized" => ("out", Me::default()),
            Look::Wrong(_) => ("offline", Me::default()),
        },
        _ => ("out", Me::default()),
    };
    AccountView {
        state: state.into(),
        name: me.name.unwrap_or_default().into(),
        about: me.about.into(),
        blocked: me.blocked,
    }
}

fn authors() -> Vec<KnownRow> {
    let Look::Got(mine) = look::<Mine>(&online::mine()) else {
        return Vec::new();
    };
    let authors = mine.authors.into_iter();
    authors
        .map(|author| KnownRow {
            route: Route::Author(Area::TaleC, author.name.clone())
                .path()
                .into(),
            blocked: author.mark == "block",
            name: author.name.into(),
        })
        .collect()
}

fn sign_in(ui: &AppWindow) {
    let stop = Arc::new(AtomicBool::new(false));
    let site = with(|state| {
        state.stop = Some(stop.clone());
        state.site.clone()
    });
    let Some(site) = site else { return };
    show_again(ui);
    let window = ui.as_weak();
    std::thread::spawn(move || {
        let gave = site.sign_in(rimelight_platform::open_uri, &stop);
        let _ = window.upgrade_in_event_loop(move |ui| {
            with(|state| state.stop = None);
            forget(&ui);
            match gave {
                Ok(()) => {
                    #[cfg(windows)]
                    rimelight_platform::focus_window(ui.window());
                }
                Err(problem) if problem.is("cancelled") => {}
                Err(problem) => announce(Tone::Danger, say(&problem, language())),
            }
        });
    });
}

/// Sends something to the website, for the first time or again to the address it has. None when it was taken off the website from
/// somewhere else.
fn send(site: &Website, known: Option<&str>, body: &Value) -> Result<Option<String>, Problem> {
    let sent = match known {
        Some(address) => site.send(Method::PUT, &online::build(address), Some(body)),
        None => site.send(Method::POST, &online::builds(), Some(body)),
    };
    match sent {
        Err(problem) if known.is_some() && problem.is("not_found") => Ok(None),
        Err(problem) => Err(problem),
        Ok(answer) => {
            let address = answer.get("address").and_then(Value::as_str);
            let address = address.ok_or_else(|| Problem("failed".to_owned()))?;
            Ok(Some(address.to_owned()))
        }
    }
}

fn tell_sent(shared: bool) {
    let language = language();
    match shared {
        true => announce(Tone::Success, language.pick("Shared", "Compartilhado")),
        false => announce(
            Tone::Warning,
            say(&Problem("not_found".to_owned()), language),
        ),
    }
}

/// Sends a guide of the player's to the website, with the pictures it doesn't have yet.
fn share_guide(ui: &AppWindow, guide: Guide, visibility: &str) {
    let blocks = core_guides::blocks(&guide.text);
    let body = json!({
        "kind": "guide",
        "tale": guide.tale,
        "name": guide.name,
        "summary": guide.summary,
        "tags": [guide.topic],
        "version": guide.version,
        "visibility": visibility,
        "blocks": blocks,
    });
    let (id, sent, visibility) = (guide.id.clone(), guide.snapshot(), visibility.to_owned());
    let shared = guide.shared;
    let has = |hash: &str| shared.as_ref().is_some_and(|s| s.sent.text.contains(hash));
    let pictures = blocks.iter().filter_map(|block| match block {
        core_guides::Block::Picture { picture, .. } if !has(picture) => Some(picture.clone()),
        _ => None,
    });
    let (pictures, folder) = (pictures.collect::<Vec<_>>(), guides::folder());
    let known = shared.map(|shared| shared.address);
    let work = move |site: &Website| {
        for hash in pictures {
            if let Some(bytes) = guides::kept_picture(&folder, &hash) {
                site.send_picture(&hash, bytes)?;
            }
        }
        send(site, known.as_deref(), &body)
    };
    act(ui, work, move |ui, address| {
        tell_sent(address.is_some());
        let shared = address.map(|address| core_guides::Shared {
            address,
            visibility,
            sent,
        });
        guides::change(ui, &id, |guide| guide.shared = shared);
    });
}

/// Sends a deck or guide of the player's to the website, for the first time or again.
fn share(ui: &AppWindow, route: &str, visibility: &str, tags: &str) {
    if let Some(guide) = guides::guide_at(route) {
        return share_guide(ui, guide, visibility);
    }
    let Some(deck) = decks::deck_at(route) else {
        return;
    };
    let tags: Vec<String> = tags.split_whitespace().map(str::to_owned).collect();
    let body = json!({
        "kind": "deck",
        "name": deck.name,
        "hero": deck.hero,
        "cards": deck.cards,
        "notes": deck.notes,
        "version": deck.version,
        "tags": tags,
        "visibility": visibility,
        "original": deck.original.as_ref().map(|original| &original.address),
    });
    let (id, sent, visibility) = (deck.id.clone(), deck.snapshot(), visibility.to_owned());
    let known = deck.shared.map(|shared| shared.address);
    let work = move |site: &Website| send(site, known.as_deref(), &body);
    act(ui, work, move |ui, address| {
        tell_sent(address.is_some());
        let shared = address.map(|address| Shared {
            address,
            visibility,
            tags,
            sent,
        });
        decks::change(ui, &id, |deck| deck.shared = shared);
    });
}

fn stop_sharing(ui: &AppWindow, route: &str) {
    let (deck, guide) = (decks::deck_at(route), guides::guide_at(route));
    let address = match (&deck, &guide) {
        (Some(deck), _) => deck.shared.as_ref().map(|shared| shared.address.clone()),
        (_, Some(guide)) => guide.shared.as_ref().map(|shared| shared.address.clone()),
        _ => None,
    };
    let Some(address) = address else { return };
    let work = move |site: &Website| {
        let path = online::build(&address);
        match site.send(Method::DELETE, &path, None) {
            Err(problem) if !problem.is("not_found") => Err(problem),
            _ => Ok(()),
        }
    };
    act(ui, work, move |ui, ()| {
        if let Some(deck) = deck {
            decks::change(ui, &deck.id, |deck| deck.shared = None);
        }
        if let Some(guide) = guide {
            guides::change(ui, &guide.id, |guide| guide.shared = None);
        }
        let text = language().pick("Not shared any more", "Não está mais compartilhado");
        announce(Tone::Success, text);
    });
}

/// How a deck is shared, for its page.
pub fn share_view(deck: &Deck) -> ShareView {
    let shared = deck.shared.as_ref();
    ShareView {
        address: shared
            .map(|s| s.address.as_str().into())
            .unwrap_or_default(),
        route: shared
            .map(|s| Route::Build(s.address.clone()).path().into())
            .unwrap_or_default(),
        visibility: shared
            .map(|s| s.visibility.as_str().into())
            .unwrap_or_default(),
        tags: shared.map(|s| s.tags.join(" ").into()).unwrap_or_default(),
        edited: shared.is_some_and(|s| s.sent != deck.snapshot()),
        fits: !deck.name.trim().is_empty() && deck.total() > 0,
    }
}

/// How the original of a copy is by now, for the copy's page.
pub fn original_view(content: &Content, language: Language, deck: &Deck) -> OriginalView {
    let Some(original) = &deck.original else {
        return OriginalView::default();
    };
    let now = look::<Build>(&online::build(&original.address));
    let gone = matches!(&now, Look::Wrong(code) if code == "not_found");
    let changes = match &now {
        Look::Got(now) if now.revision > original.revision => {
            changes(content, language, &original.seen, now)
        }
        _ => Vec::new(),
    };
    let name = match &now {
        Look::Got(now) => &now.name,
        _ => &original.seen.name,
    };
    OriginalView {
        address: original.address.as_str().into(),
        route: Route::Build(original.address.clone()).path().into(),
        name: name.as_str().into(),
        gone,
        changes: model(changes),
    }
}

/// What an original has different from what the player saw, one line each.
fn changes(
    content: &Content,
    language: Language,
    seen: &Snapshot,
    now: &Build,
) -> Vec<SharedString> {
    let name = |id: &str| {
        let gone = language.pick("a card that is gone", "uma carta que saiu do jogo");
        content
            .library
            .name(language, id)
            .unwrap_or(gone)
            .to_owned()
    };
    let line = |difference| match difference {
        Difference::Name => {
            let text = language.pick("It has another name: {}", "Tem outro nome: {}");
            text.replace("{}", &now.name)
        }
        Difference::Hero(_, Some(hero)) => {
            let text = language.pick("Another hero: {}", "Outro herói: {}");
            text.replace("{}", &name(&hero))
        }
        Difference::Hero(_, None) => language
            .pick("It has no hero any more", "Não tem mais herói")
            .to_owned(),
        Difference::Card(id, 0, now) => {
            let text = language.pick("New: {n}× {}", "Nova: {n}× {}");
            text.replace("{n}", &now.to_string())
                .replace("{}", &name(&id))
        }
        Difference::Card(id, _, 0) => {
            let text = language.pick("Taken out: {}", "Retirada: {}");
            text.replace("{}", &name(&id))
        }
        Difference::Card(id, was, now) => {
            format!("{}: {was} → {now}", name(&id))
        }
        Difference::Notes => language
            .pick("The notes are different", "As anotações mudaram")
            .to_owned(),
    };
    let differences = seen.differences(&Deck::from_build(now).snapshot());
    differences
        .into_iter()
        .map(line)
        .map(SharedString::from)
        .collect()
}

/// Changes the copy at `route` as its original changed, or only remembers that the player saw it.
pub fn follow_original(ui: &AppWindow, route: &str, take: bool) {
    let Some(deck) = decks::deck_at(route) else {
        return;
    };
    let Some(original) = &deck.original else {
        return;
    };
    let Look::Got(now) = look::<Build>(&online::build(&original.address)) else {
        return;
    };
    decks::change(ui, &deck.id, |deck| {
        if take {
            deck.follow(&now);
        } else if let Some(original) = &mut deck.original {
            original.seen = Deck::from_build(&now).snapshot();
            original.revision = now.revision;
        }
    });
    if let Some(renamed) = with(|state| state.renamed.clone()) {
        renamed();
    }
}

fn wire_builds(ui: &AppWindow) {
    let global = ui.global::<Builds>();
    global.on_list(|route, from, words, hero, tag, sort, pages, _| {
        let tale = match Route::parse(&route) {
            Some(Route::Guides(area)) => Some(area),
            _ => None,
        };
        let search = Search {
            kind: if tale.is_some() { "guide" } else { "deck" }.to_owned(),
            tale: tale.map(|area| area.id().to_owned()).unwrap_or_default(),
            words: words.into(),
            hero: hero.into(),
            tag: tag.into(),
            sort: sort.into(),
            ..Search::default()
        };
        match from.as_str() {
            "everyone" => list(search, pages),
            "mine" if tale.is_some() => my_guides(&search),
            from => own_list(from, &search),
        }
    });
    global.on_view(|route, _| view(&route));
    global.on_author(|route, _| author(&route));
    global.on_by_author(|route, pages, _| match Route::parse(&route) {
        Some(Route::Author(_, author)) => {
            let search = Search {
                author,
                ..Search::default()
            };
            list(search, pages)
        }
        _ => BuildsView::default(),
    });
    // The marks on a deck or an author.
    let marks = |of: fn(&str) -> String, name: &'static str| {
        let window = ui.as_weak();
        move |what: SharedString, on: bool| {
            if let Some(ui) = window.upgrade() {
                mark(&ui, format!("{}/{name}", of(&what)), on);
            }
        }
    };
    global.on_vote(marks(online::build, "vote"));
    global.on_follow(marks(online::build, "follow"));
    global.on_follow_author(marks(online::author, "follow"));
    global.on_block_author(marks(online::author, "block"));
    let window = ui.as_weak();
    global.on_copy(move |address| {
        if let Some(ui) = window.upgrade()
            && let Look::Got(build) = look::<Build>(&online::build(&address))
        {
            copy(&ui, &build);
        }
    });
    let window = ui.as_weak();
    global.on_report(move |address, kind, text| {
        let Some(ui) = window.upgrade() else { return };
        // The website takes 1000 characters.
        let text: String = text.chars().take(1000).collect();
        let body = json!({ "kind": kind.as_str(), "text": text });
        let path = format!("{}/report", online::build(&address));
        let work = move |site: &Website| site.send(Method::POST, &path, Some(&body));
        act(&ui, work, |_, _| {
            let text = language().pick(
                "Thank you. Staff will look at it",
                "Obrigado. A equipe vai ver",
            );
            announce(Tone::Success, text);
        });
    });
}

/// Makes a deck of the player's own from a shared one. The player's own shared deck opens the one it came from.
fn copy(ui: &AppWindow, build: &Build) {
    if build.is_guide() {
        // Only the player's own.
        match guides::shared_as(&build.address) {
            Some(id) => {
                let tale = guides::tale(build.tale.as_deref().unwrap_or_default());
                open(ui, &Route::MyGuide(tale, id));
            }
            None => guides::put(ui, Guide::from_build(build)),
        }
        return;
    }
    if !build.mine {
        decks::put(ui, Deck::copy_of(build));
        return;
    }
    if let Some(id) = decks::shared_as(&build.address) {
        open(ui, &Route::Deck(id));
        return;
    }
    // It was made on another computer.
    let deck = Deck::from_build(build);
    let shared = Shared {
        address: build.address.clone(),
        visibility: build.visibility.clone(),
        tags: build.tags.clone(),
        sent: deck.snapshot(),
    };
    decks::put(
        ui,
        Deck {
            shared: Some(shared),
            ..deck
        },
    );
}

/// The first `pages` pages of what everyone can see.
fn list(search: Search, pages: i32) -> BuildsView {
    let (mut rows, mut more) = (Vec::new(), false);
    for page in 0..usize::try_from(pages).unwrap_or(1) {
        let search = Search {
            skip: page * PAGE,
            ..search.clone()
        };
        match look::<online::Builds>(&search.path()) {
            Look::Got(found) => {
                rows.extend(found.builds.iter().map(row));
                more = found.more;
            }
            wrong if page == 0 => {
                return BuildsView {
                    state: wrong.state(),
                    ..Default::default()
                };
            }
            _ => break,
        }
    }
    BuildsView {
        state: "ready".into(),
        rows: model(rows),
        more,
    }
}

/// What the player shares or follows. It comes in one piece, so it is searched here.
fn own_list(from: &str, search: &Search) -> BuildsView {
    if with(|state| state.site.signed_in()) != Some(true) {
        return BuildsView {
            state: "unauthorized".into(),
            ..Default::default()
        };
    }
    let mine = look::<Mine>(&online::mine());
    let state = mine.state();
    let Look::Got(mine) = mine else {
        return BuildsView {
            state,
            ..Default::default()
        };
    };
    let found = match from {
        "mine" => mine.builds,
        _ => mine.following,
    };
    let found = pick(found, search);
    BuildsView {
        state,
        rows: model(found.iter().map(row).collect()),
        more: false,
    }
}

/// The player's guides of a Tale: those on this computer, and those that were shared from another one.
fn my_guides(search: &Search) -> BuildsView {
    let language = language();
    let tale = guides::tale(&search.tale);
    let mine = match with(|state| state.site.signed_in()) {
        Some(true) => match look::<Mine>(&online::mine()) {
            Look::Got(mine) => mine.builds,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let mut found = Vec::new();
    for guide in guides::of_tale(tale) {
        let shared = guide.shared.as_ref();
        let there = shared.and_then(|s| mine.iter().find(|b| b.address == s.address));
        let name = match guide.name.trim() {
            "" => language.pick("Guide", "Guia"),
            name => name,
        };
        let build = Build {
            kind: "guide".to_owned(),
            tale: Some(guide.tale.clone()),
            name: name.to_owned(),
            summary: Some(guide.summary.clone()),
            tags: vec![guide.topic.clone()],
            ..there.cloned().unwrap_or_default()
        };
        let state = match shared {
            _ if build.removed => language.pick("Removed by staff", "Removido pela equipe"),
            None => language.pick("Not shared", "Não compartilhado"),
            Some(shared) => decks::shared_with(&shared.visibility, language),
        };
        found.push((build, Route::MyGuide(tale, guide.id), state));
    }
    for build in mine {
        if guides::shared_as(&build.address).is_none() {
            let route = page_of(&build.address, build.tale.as_deref());
            let state = decks::shared_with(&build.visibility, language);
            found.push((build, route, state));
        }
    }
    found.retain(|(build, ..)| fits(build, search));
    match search.sort.as_str() {
        "votes" => found.sort_by_key(|(build, ..)| std::cmp::Reverse(build.votes)),
        "followers" => found.sort_by_key(|(build, ..)| std::cmp::Reverse(build.followers)),
        _ => {}
    }
    let rows = found
        .iter()
        .map(|(build, route, state)| row_of(build, route, state));
    BuildsView {
        state: "ready".into(),
        rows: model(rows.collect()),
        more: false,
    }
}

fn fits(build: &Build, search: &Search) -> bool {
    let author = build.author.as_deref().unwrap_or_default();
    let summary = build.summary.as_deref().unwrap_or_default();
    let text = fold(&format!("{} {author} {summary}", build.name));
    let is = |wanted: &str, has: Option<&str>| wanted.is_empty() || has == Some(wanted);
    fold(&search.words)
        .split_whitespace()
        .all(|word| text.contains(word))
        && is(&search.kind, Some(&build.kind))
        && is(&search.tale, build.tale.as_deref())
        && is(&search.hero, build.hero.as_deref())
        && (search.tag.is_empty() || build.tags.contains(&search.tag))
}

/// The builds that fit a search, in its order.
fn pick(mut builds: Vec<Build>, search: &Search) -> Vec<Build> {
    builds.retain(|build| fits(build, search));
    // The website gives the newest first.
    match search.sort.as_str() {
        "votes" => builds.sort_by_key(|build| std::cmp::Reverse(build.votes)),
        "followers" => builds.sort_by_key(|build| std::cmp::Reverse(build.followers)),
        _ => {}
    }
    builds
}

fn author_name(build: &Build, language: Language) -> &str {
    let gone = language.pick("Former player", "Ex-jogador");
    build.author.as_deref().unwrap_or(gone)
}

/// A tag of a deck, or the topic of a guide.
fn label_of<'a>(build: &Build, tag: &'a str, language: Language) -> &'a str {
    match build.is_guide() {
        true => core_guides::topic_label(tag, language),
        false => tag_label(tag, language),
    }
}

fn row(build: &Build) -> TableDataRow {
    let language = language();
    let state = match build.removed {
        true => language.pick("Removed by staff", "Removido pela equipe"),
        // The list doesn't bring what is in a guide.
        false if build.is_guide() => match ask(|c, _| c.library.version == build.version) {
            true => language.pick("Up to date", "Atualizado"),
            false => language.pick("For an older version", "Para uma versão anterior"),
        },
        false => ask(|c, l| decks::state(c, l, &Deck::from_build(build))),
    };
    let route = page_of(&build.address, build.tale.as_deref());
    row_of(build, &route, state)
}

fn row_of(build: &Build, route: &Route, state: &str) -> TableDataRow {
    let language = language();
    let label = |tag: &String| label_of(build, tag, language).to_owned();
    let tags: Vec<String> = build.tags.iter().map(label).collect();
    let hero = build.hero.as_deref();
    let hero = ask(|c, l| c.library.name(l, hero?).map(str::to_owned));
    let about = build.summary.clone().or(hero);
    let cells: [SharedString; 7] = [
        build.name.as_str().into(),
        author_name(build, language).into(),
        about.unwrap_or_default().into(),
        tags.join(", ").into(),
        build.votes.to_string().into(),
        build.followers.to_string().into(),
        state.into(),
    ];
    TableDataRow {
        id: route.path().into(),
        cells: model(cells.to_vec()),
        icon: match (build.featured, build.is_guide()) {
            (true, _) => "star",
            (_, true) => "book-open",
            _ => "layers",
        }
        .into(),
        ..Default::default()
    }
}

fn view(route: &str) -> BuildView {
    let Some(Route::Build(address) | Route::Guide(_, address)) = Route::parse(route) else {
        return BuildView::default();
    };
    let build = look::<Build>(&online::build(&address));
    let state = build.state();
    let Look::Got(build) = build else {
        return BuildView {
            state,
            ..Default::default()
        };
    };
    let language = language();
    let marked = |mark: &str| build.marks.iter().any(|m| m == mark);
    let copy = Deck::from_build(&build);
    let mut deck = ask(|content, l| decks::view(content, l, &copy));
    // This page shows the hero's name. The page of the player's own deck needs its id.
    deck.hero =
        ask(|c, l| c.library.name(l, &deck.hero).map(SharedString::from)).unwrap_or_default();
    let tags = build.tags.iter();
    let tags = tags.map(|tag| label_of(&build, tag, language).into());
    let blocks = build.blocks.as_deref().unwrap_or_default();
    let area = build.tale.as_deref().map_or(Area::TaleC, guides::tale);
    let fresh = |content: &Content, l| match build.is_guide() {
        true => guides::state(content, l, blocks, &build.version),
        false => decks::state(content, l, &copy),
    };
    BuildView {
        state,
        guide: build.is_guide(),
        summary: build.summary.as_deref().unwrap_or_default().into(),
        rows: model(ask(|content, l| guides::rows(&content.library, l, blocks))),
        minutes: guides::minutes(blocks),
        deck,
        address: build.address.as_str().into(),
        author: build.author.as_deref().unwrap_or_default().into(),
        author_route: build
            .author
            .clone()
            .map(|author| Route::Author(area, author).path().into())
            .unwrap_or_default(),
        tags: model(tags.collect()),
        fresh: ask(fresh).into(),
        votes: build.votes.cast_signed(),
        followers: build.followers.cast_signed(),
        voted: marked("vote"),
        followed: marked("follow"),
        featured: build.featured,
        mine: build.mine,
        removed: build.removed,
        reason: build.removed_reason.unwrap_or_default().into(),
        original_route: build
            .original
            .map(|address| Route::Build(address).path().into())
            .unwrap_or_default(),
    }
}

fn author(route: &str) -> AuthorView {
    let Some(Route::Author(_, name)) = Route::parse(route) else {
        return AuthorView::default();
    };
    let author = look::<Author>(&online::author(&name));
    let state = author.state();
    let Look::Got(author) = author else {
        return AuthorView {
            state,
            ..Default::default()
        };
    };
    let marked = |mark: &str| author.mark.as_deref() == Some(mark);
    AuthorView {
        state,
        followed: marked("follow"),
        blocked: marked("block"),
        name: author.name.as_str().into(),
        about: author.about.as_str().into(),
        followers: author.followers.cast_signed(),
        mine: author.mine,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_player_follows_is_searched_here() {
        let build = |name: &str, author: &str, votes, tags: &[&str]| Build {
            name: name.to_owned(),
            author: Some(author.to_owned()),
            votes,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..Build::default()
        };
        let all = [
            build("Énorme pack", "Ana", 1, &["fast"]),
            build("Bears", "João", 5, &[]),
        ];
        let find = |words: &str, tag: &str, sort: &str| -> Vec<String> {
            let search = Search {
                words: words.to_owned(),
                tag: tag.to_owned(),
                sort: sort.to_owned(),
                ..Search::default()
            };
            let found = pick(all.to_vec(), &search).into_iter();
            found.map(|build| build.name).collect()
        };
        assert_eq!(find("", "", "new"), ["Énorme pack", "Bears"]);
        let mut guide = build("How to start", "Ana", 0, &["beginner"]);
        guide.kind = "guide".to_owned();
        guide.tale = Some("tale-c".to_owned());
        guide.summary = Some("Your first bears".to_owned());
        let search = |kind: &str, tale: &str, words: &str| Search {
            kind: kind.to_owned(),
            tale: tale.to_owned(),
            words: words.to_owned(),
            ..Search::default()
        };
        assert!(fits(&guide, &search("guide", "tale-c", "bears")));
        assert!(!fits(&guide, &search("guide", "grand-crusade", "")));
        assert!(!fits(&guide, &search("deck", "", "")));
        assert_eq!(find("", "", "votes"), ["Bears", "Énorme pack"]);
        assert_eq!(find("enorme ana", "", ""), ["Énorme pack"]);
        assert_eq!(find("joao", "", ""), ["Bears"]);
        assert_eq!(find("", "fast", ""), ["Énorme pack"]);
    }

    #[test]
    fn a_notice_reads_well() {
        let item = Item {
            what: What::Changed,
            address: "bcdf2345".to_owned(),
            guide: None,
            name: "Wolves".to_owned(),
            author: Some("Ana".to_owned()),
            at: 0,
            unread: true,
        };
        let (title, body) = telling(&item, Language::English);
        assert_eq!(
            (title.as_str(), body.as_str()),
            ("A deck you follow changed", "Wolves by Ana")
        );
        let new = Item {
            what: What::New,
            author: None,
            ..item
        };
        assert_eq!(
            telling(&new, Language::Portuguese).0,
            "Novo baralho de Ex-jogador"
        );
        let times = [30, 60, 3_599, 3_600, 86_399, 172_800].map(|s| ago(s, Language::English));
        assert_eq!(times, ["now", "1 min", "59 min", "1 h", "23 h", "2 d"]);
    }

    #[test]
    fn a_deck_knows_whether_the_website_has_it_as_it_is() {
        let mut deck = Deck::new("Pack", "1.0.0");
        deck.add("wolf", 2);
        assert_eq!(share_view(&deck).address, "");
        deck.shared = Some(Shared {
            address: "bcdf2345".to_owned(),
            visibility: "link".to_owned(),
            tags: vec!["slow".to_owned()],
            sent: deck.snapshot(),
        });
        let shown = share_view(&deck);
        assert_eq!(shown.route, "/tale-c/decks/bcdf2345");
        assert!(shown.fits && !shown.edited);
        assert_eq!(shown.tags, "slow");
        assert_eq!(with_tag("slow", "fast", true), "fast slow");
        assert_eq!(with_tag("fast slow", "slow", false), "fast");
        deck.add("wolf", 1);
        assert!(share_view(&deck).edited);
    }
}
