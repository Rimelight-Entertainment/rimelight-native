//! The player's guides behind their page (ui/guides.slint), and the pictures and texts of every guide. Every change is saved at
//! once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use companion_core::Language;
use companion_core::decks::{Shared as SharedDeck, Shelf};
use companion_core::guides::{self, Block, Guide, NAME_MOST, Need, SUMMARY_MOST, TOPICS};
use companion_core::nav::{Area, Route};
use companion_core::online::{address_in, hash_of};
use companion_core::pack::{Library, fold};
use companion_core::store::Content;
use rimelight_ui_kit::toast::{Tone, announce};
use slint::{ComponentHandle as _, Image, SharedString};

use crate::generated::{
    AppWindow, Companion, GuideHit, GuideNeed, GuideView, Guides, Placed, SelectItem, ShareView,
    TextRow,
};
use crate::pages::{ask, image_of, language, model, styled};
use crate::{decks, online};

/// The website takes pictures up to 2 MB.
const PICTURE_MOST: usize = 2 * 1024 * 1024;
/// The sizes a picture is tried in, until it fits.
const SIDES: [u32; 3] = [1600, 1100, 700];
/// How many things to put in are offered.
const HITS: usize = 8;

#[derive(Default)]
struct State {
    shelf: Option<Shelf<Guide>>,
    /// Where the player's pictures are kept, each under its hash.
    folder: PathBuf,
    /// The pictures of guides by hash. `None` while one is on its way, or when it can't be had.
    pictures: HashMap<String, Option<Image>>,
    window: slint::Weak<AppWindow>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Runs `f` on the guides. `None` before they are read.
fn on_shelf<T>(f: impl FnOnce(&mut Shelf<Guide>) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().shelf.as_mut().map(f))
}

/// The guide of the player's that a route is about.
pub fn guide_at(route: &str) -> Option<Guide> {
    match Route::parse(route) {
        Some(Route::MyGuide(_, id)) => on_shelf(|shelf| shelf.get(&id).cloned())?,
        _ => None,
    }
}

/// The name of the guide a route is about, when it has one.
pub fn name_of(route: &Route) -> Option<String> {
    let name = guide_at(&route.path())?.name;
    Some(name).filter(|name| !name.trim().is_empty())
}

/// The player's guides of a Tale.
pub fn of_tale(tale: Area) -> Vec<Guide> {
    let of_tale = |guide: &&Guide| guide.tale == tale.id();
    on_shelf(|shelf| shelf.all.iter().filter(of_tale).cloned().collect()).unwrap_or_default()
}

/// The id of the guide that is shared at this address.
pub fn shared_as(address: &str) -> Option<String> {
    let here = |guide: &&Guide| guide.shared.as_ref().is_some_and(|s| s.address == address);
    on_shelf(|shelf| Some(shelf.all.iter().find(here)?.id.clone()))?
}

/// The Tale a guide says it is about. One this app doesn't show yet is under Grand Crusade.
pub fn tale(name: &str) -> Area {
    let area = Area::from_id(name).filter(|area| area.is_open() && *area != Area::Home);
    area.unwrap_or(Area::GrandCrusade)
}

fn save(shelf: &Shelf<Guide>) {
    if let Err(reason) = shelf.save() {
        rimelight_platform::log_line(&format!("the guides: {reason}"));
        let text = "Your guides could not be saved";
        announce(
            Tone::Danger,
            language().pick(text, "Não foi possível salvar seus guias"),
        );
    }
}

fn show_again(ui: &AppWindow) {
    let global = ui.global::<Guides>();
    global.set_revision(global.get_revision().wrapping_add(1));
}

/// Changes a guide, keeps it, and shows it again.
pub fn change(ui: &AppWindow, id: &str, f: impl FnOnce(&mut Guide)) {
    on_shelf(|shelf| {
        if let Some(guide) = shelf.get_mut(id) {
            f(guide);
            save(shelf);
        }
    });
    show_again(ui);
}

/// Forgets that guides are on the website: the account they were shared with is gone.
pub fn unshare_all(ui: &AppWindow) {
    on_shelf(|shelf| {
        for guide in &mut shelf.all {
            guide.shared = None;
        }
        save(shelf);
    });
    show_again(ui);
}

/// Puts a guide with the others and opens it.
pub fn put(ui: &AppWindow, guide: Guide) {
    let area = tale(&guide.tale);
    let id = on_shelf(|shelf| {
        let id = shelf.put(guide);
        save(shelf);
        id
    });
    show_again(ui);
    if let Some(id) = id {
        open(ui, &Route::MyGuide(area, id));
    }
}

fn open(ui: &AppWindow, route: &Route) {
    ui.global::<Companion>().invoke_open(route.path().into());
}

/// The names of the pictures on this computer.
fn kept_pictures() -> Vec<String> {
    let folder = STATE.with(|state| state.borrow().folder.clone());
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files
        .filter_map(|file| file.file_name().into_string().ok())
        .collect()
}

/// The bytes of a picture the player put in a guide. None when it was put in on another computer.
pub fn kept_picture(folder: &Path, hash: &str) -> Option<Vec<u8>> {
    fs::read(folder.join(hash)).ok()
}

pub fn folder() -> PathBuf {
    STATE.with(|state| state.borrow().folder.clone())
}

/// A picture of a guide: from this computer, or from the website. The pages are drawn again when it is here.
fn picture(hash: &str) -> Image {
    let known = STATE.with(|state| {
        let pictures = &mut state.borrow_mut().pictures;
        let known = pictures.get(hash).cloned();
        if known.is_none() {
            pictures.insert(hash.to_owned(), None);
        }
        known
    });
    if let Some(known) = known {
        return known.unwrap_or_default();
    }
    let (window, folder) = STATE.with(|state| {
        let state = state.borrow();
        (state.window.clone(), state.folder.clone())
    });
    let (site, hash) = (online::site(), hash.to_owned());
    std::thread::spawn(move || {
        let bytes = kept_picture(&folder, &hash).or_else(|| {
            let path = companion_core::online::picture(&hash);
            site?.get(&path).ok()
        });
        let read = bytes.map(|bytes| rimelight_picture::load_bytes(&bytes));
        let _ = window.upgrade_in_event_loop(move |ui| {
            match read {
                Some(Ok(picture)) => {
                    let image = image_of(&picture);
                    STATE.with(|state| state.borrow_mut().pictures.insert(hash, Some(image)));
                    crate::pages::show_again(&ui);
                }
                Some(Err(reason)) => {
                    rimelight_platform::log_line(&format!("picture {hash}: {reason}"));
                }
                // There is no connection. The next page that has it asks again.
                None => STATE.with(|state| {
                    state.borrow_mut().pictures.remove(&hash);
                }),
            }
        });
    });
    Image::default()
}

/// Asks for a picture, makes it small enough and keeps it. Gives its name.
fn pick_picture(language: Language) -> Option<String> {
    let kinds = language.pick("Pictures", "Imagens");
    let kinds: rimelight_platform::FileFilter<'_> =
        &[(kinds, &["png", "jpg", "jpeg", "webp", "bmp"])];
    let file = rimelight_platform::pick_files(kinds, false).pop()?;
    let kept = keep_picture(&file, &folder());
    if let Err(reason) = &kept {
        rimelight_platform::log_line(&format!("a guide's picture: {reason}"));
        let text = language.pick(
            "This picture can't be used. Try another one",
            "Não dá para usar esta imagem. Tente outra",
        );
        announce(Tone::Danger, text);
    }
    kept.ok()
}

/// Writes the picture again, so nothing but the picture is in it: a photo can say where it was taken.
fn keep_picture(file: &Path, folder: &Path) -> Result<String, String> {
    let picture = rimelight_picture::load(file)?;
    let solid = picture
        .rgba
        .iter()
        .skip(3)
        .step_by(4)
        .all(|alpha| *alpha == 255);
    for side in SIDES {
        let small = picture.fit(side, side);
        // A screenshot is sharper as a PNG, and a photo is much smaller as a JPEG.
        for kind in ["png", "jpg"] {
            if kind == "jpg" && !solid {
                continue;
            }
            let bytes = rimelight_picture::encode(&small, kind)?;
            let most = if kind == "png" {
                PICTURE_MOST / 4
            } else {
                PICTURE_MOST
            };
            if bytes.len() <= if solid { most } else { PICTURE_MOST } {
                let hash = hash_of(&bytes);
                fs::create_dir_all(folder).map_err(|e| e.to_string())?;
                fs::write(folder.join(&hash), &bytes).map_err(|e| e.to_string())?;
                return Ok(hash);
            }
        }
    }
    Err("it is too large".to_owned())
}

/// Reads the guides in `folder` and answers the page. `renamed` runs when the name of a guide changes.
pub fn start(ui: &AppWindow, folder: &Path, renamed: impl Fn() + 'static) {
    STATE.with(|state| {
        *state.borrow_mut() = State {
            shelf: Some(Shelf::load(folder)),
            folder: folder.join("guide-pictures"),
            pictures: HashMap::new(),
            window: ui.as_weak(),
        };
    });
    let global = ui.global::<Guides>();
    global.on_view(|route, preview, _| {
        let guide = guide_at(&route);
        guide.map_or_else(GuideView::default, |guide| {
            ask(|c, l| view(c, l, &guide, preview))
        })
    });
    global.on_topics(|_| {
        let topic = |topic: &str| SelectItem {
            value: topic.into(),
            label: guides::topic_label(topic, language()).into(),
            ..Default::default()
        };
        model(TOPICS.into_iter().map(topic).collect())
    });
    global.on_hits(|tool, words, _| model(ask(|c, l| hits(&c.library, l, &tool, &words))));
    global.on_part(|route, part| {
        let guide = guide_at(&route).unwrap_or_default();
        match part.as_str() {
            "name" => guide.name.into(),
            "summary" => guide.summary.into(),
            "topic" => guide.topic.into(),
            _ => ask(|c, l| guides::to_writer(&guide.text, &c.library, l)).into(),
        }
    });
    global.on_place(|text, from, to, tool, words| {
        let byte = |at: i32| usize::try_from(at).unwrap_or_default();
        let placed = guides::place(&text, byte(from), byte(to), &tool, &words);
        Placed {
            text: placed.text.into(),
            from: placed.from as i32,
            to: placed.to as i32,
        }
    });
    global.on_pick_picture(|| {
        let picked = pick_picture(language());
        picked
            .map(|hash| guides::picture_line(&hash).into())
            .unwrap_or_default()
    });

    // Changes the guide of a route, keeps it, and shows it again.
    let weak = ui.as_weak();
    let change = Rc::new(move |route: &str, f: &dyn Fn(&mut Guide)| {
        if let (Some(ui), Some(Route::MyGuide(_, id))) = (weak.upgrade(), Route::parse(route)) {
            self::change(&ui, &id, f);
        }
    });
    let set = change.clone();
    global.on_write(move |route, part, value| {
        let value = value.to_string();
        let text = match part.as_str() {
            "text" => ask(|c, l| guides::from_writer(&value, &c.library, l, &kept_pictures())),
            _ => value,
        };
        set(&route, &|guide| {
            let place = match part.as_str() {
                "name" => &mut guide.name,
                "summary" => &mut guide.summary,
                "topic" => &mut guide.topic,
                _ => &mut guide.text,
            };
            place.clone_from(&text);
        });
        if part == "name" {
            renamed();
        }
    });
    global.on_checked(move |route| change(&route, &|guide| guide.version = version_now()));
    let weak = ui.as_weak();
    global.on_create(move |route| {
        if let (Some(ui), Some(Route::Guides(area))) = (weak.upgrade(), Route::parse(&route)) {
            put(&ui, Guide::new(area.id(), &version_now()));
        }
    });
    let weak = ui.as_weak();
    global.on_remove(move |route| {
        if let (Some(ui), Some(Route::MyGuide(area, id))) = (weak.upgrade(), Route::parse(&route)) {
            on_shelf(|shelf| {
                shelf.remove(&id);
                save(shelf);
            });
            sweep();
            show_again(&ui);
            open(&ui, &Route::Guides(area));
        }
    });
}

/// Deletes the pictures that no guide has any more.
fn sweep() {
    let texts: Vec<String> =
        on_shelf(|shelf| shelf.all.iter().map(|guide| guide.text.clone()).collect())
            .unwrap_or_default();
    let folder = folder();
    for hash in kept_pictures() {
        if !texts.iter().any(|text| text.contains(&hash)) {
            let _ = fs::remove_file(folder.join(hash));
        }
    }
}

fn version_now() -> String {
    ask(|content, _| content.library.version.clone())
}

fn view(content: &Content, language: Language, guide: &Guide, preview: bool) -> GuideView {
    let needs = guide.needs(&content.library);
    let blocks = guides::blocks(&guide.text);
    let shared = guide.shared.as_ref();
    let word = |f: fn(&guides::Shared) -> &str| -> SharedString {
        shared.map(|s| f(s).into()).unwrap_or_default()
    };
    let share = ShareView {
        address: word(|s| &s.address),
        route: shared
            .map(|s| {
                Route::Guide(tale(&guide.tale), s.address.clone())
                    .path()
                    .into()
            })
            .unwrap_or_default(),
        visibility: word(|s| &s.visibility),
        tags: SharedString::default(),
        edited: shared.is_some_and(|s| s.sent != guide.snapshot()),
        fits: needs.iter().all(|(_, met)| *met),
    };
    let need = |(need, met): (Need, bool)| GuideNeed {
        label: need_label(need, language).into(),
        met,
    };
    GuideView {
        known: true,
        version: guide.version.as_str().into(),
        old: guides::is_old(&blocks, &guide.version, &content.notes),
        needs: model(needs.into_iter().map(need).collect()),
        rows: model(match preview {
            true => rows(&content.library, language, &blocks),
            false => Vec::new(),
        }),
        share,
    }
}

fn need_label(need: Need, language: Language) -> String {
    match need {
        Need::Name => language
            .pick("A title of up to {} letters", "Um título de até {} letras")
            .replace("{}", &NAME_MOST.to_string()),
        Need::Summary => language
            .pick(
                "What it is about, in up to {} letters",
                "Do que se trata, em até {} letras",
            )
            .replace("{}", &SUMMARY_MOST.to_string()),
        Need::Topic => language.pick("A topic", "Um assunto").to_owned(),
        Need::Text => language.pick("Some text", "Algum texto").to_owned(),
        Need::Mentions => language
            .pick(
                "Everything in [[ ]] is in the game",
                "Tudo o que está em [[ ]] existe no jogo",
            )
            .to_owned(),
        Need::Size => language
            .pick(
                "At most 40,000 letters and 30 pictures",
                "No máximo 40.000 letras e 30 imagens",
            )
            .to_owned(),
    }
}

/// What a state says of a guide: whether something it mentions changed since it was written.
pub fn state(
    content: &Content,
    language: Language,
    blocks: &[Block],
    version: &str,
) -> &'static str {
    match guides::is_old(blocks, version, &content.notes) {
        true => language.pick("Something in it changed", "Algo nele mudou"),
        false => language.pick("Up to date", "Atualizado"),
    }
}

/// How many minutes a guide takes to read, at 200 words a minute.
pub fn minutes(blocks: &[Block]) -> i32 {
    let words = blocks.iter().map(|block| match block {
        Block::Heading { text } | Block::Text { text } => text.split_whitespace().count(),
        Block::List { items, .. } => items.iter().map(|i| i.split_whitespace().count()).sum(),
        _ => 0,
    });
    i32::try_from(words.sum::<usize>().div_ceil(200).max(1)).unwrap_or(1)
}

/// The blocks of a guide as the pages draw them.
pub fn rows(library: &Library, language: Language, blocks: &[Block]) -> Vec<TextRow> {
    let row = |kind: &str, markdown: &str| TextRow {
        kind: kind.into(),
        words: styled(markdown),
        ..Default::default()
    };
    let words = |text: &str| guides::markdown(text, library, language);
    let link = |kind: &str, label: &str, to: &str| TextRow {
        code: kind.into(),
        ..row("link", &companion_core::pack::link(label, to))
    };
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Heading { text } => out.push(row("heading", &format!("**{}**", words(text)))),
            Block::Text { text } => out.push(row("text", &words(text))),
            Block::List { numbered, items } => {
                for (at, item) in items.iter().enumerate() {
                    let number = if *numbered {
                        format!("{}.", at + 1)
                    } else {
                        String::new()
                    };
                    out.push(TextRow {
                        code: number.into(),
                        ..row("item", &words(item))
                    });
                }
            }
            Block::Picture { picture, text } => {
                out.push(TextRow {
                    picture: self::picture(picture),
                    ..row("picture", "")
                });
                if !text.is_empty() {
                    out.push(row("text", &format!("*{}*", words(text))));
                }
            }
            Block::Video { video, text } => {
                let label = match text.as_str() {
                    "" => language.pick("Watch it on YouTube", "Assistir no YouTube"),
                    text => text,
                };
                out.push(link("video", label, &format!("https://youtu.be/{video}")));
            }
            Block::Deck { address } => {
                let deck = online::shared(address).map(|deck| deck.name);
                let label = deck.as_deref();
                let label = label.unwrap_or(language.pick("A deck", "Um baralho"));
                let to = Route::Build(address.clone()).path();
                out.push(link("deck", label, &to));
            }
        }
    }
    out
}

/// What there is to put in a guide for some words.
fn hits(library: &Library, language: Language, tool: &str, words: &str) -> Vec<GuideHit> {
    let hit = |label: &str, detail: &str, put: String| GuideHit {
        label: label.into(),
        detail: detail.into(),
        words: put.into(),
    };
    let words = words.trim();
    match tool {
        "mention" if !words.is_empty() => {
            let found = library.search(language, words, HITS).into_iter();
            let name = |id: &str| guides::mention(library, language, id);
            found
                .filter_map(|found| {
                    let page = found.page;
                    Some(hit(&page.name, &found.list.label, name(&page.id)?))
                })
                .collect()
        }
        "video" => {
            let add = language.pick("Add this video", "Adicionar este vídeo");
            let video = guides::video_in(words).into_iter();
            video
                .map(|id| hit(add, "", format!("https://youtu.be/{id}")))
                .collect()
        }
        "deck" => {
            let link = |address: &str| format!("https://rimelight.com/b/{address}");
            if let Some(address) = address_in(words) {
                let add = language.pick("Add this deck", "Adicionar este baralho");
                return vec![hit(add, "", link(address))];
            }
            let fits = |shared: &SharedDeck| shared.visibility != "me";
            let decks = decks::all_decks().into_iter();
            decks
                .filter(|deck| fold(&deck.name).contains(&fold(words)))
                .filter_map(|deck| {
                    let shared = deck.shared.as_ref().filter(|shared| fits(shared))?;
                    let detail = language.pick("Your deck", "Seu baralho");
                    Some(hit(&deck.name, detail, link(&shared.address)))
                })
                .take(HITS)
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_kept_small_and_named_by_its_bytes() {
        let folder =
            std::env::temp_dir().join(format!("companion-pictures-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("big.png");
        let side = 1800_u32;
        let big = rimelight_picture::Picture {
            rgba: [10, 200, 30, 255].repeat((side * 20) as usize),
            w: side,
            h: 20,
        };
        rimelight_picture::save(&big, &file).expect("a picture");
        let kept = folder.join("kept");
        let hash = keep_picture(&file, &kept).expect("a name");
        let bytes = kept_picture(&kept, &hash).expect("the picture");
        assert_eq!(hash_of(&bytes), hash);
        let read = rimelight_picture::load_bytes(&bytes).expect("a picture");
        assert_eq!(read.w, 1600);
        fs::remove_dir_all(&folder).expect("no folder");
    }
}
