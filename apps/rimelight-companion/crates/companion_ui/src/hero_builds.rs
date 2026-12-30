//! The player's Grand Crusade hero builds behind their pages (ui/hero_builds.slint). Every change is saved at once.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use companion_core::Language;
use companion_core::decks::Shelf;
use companion_core::hero_builds::{Ability, BASICS, Category, Crusade, Hero, HeroBuild, Slot};
use companion_core::store::Content;
use companion_nav::Route;
use rimelight_ui_kit::toast::{Tone, announce};
use slint::{ComponentHandle as _, SharedString};

use crate::generated::{
    AppWindow, Companion, HeroBuildSheet, HeroBuilds, ModifierView, PickView, SelectItem, StatView,
    TableDataRow,
};
use crate::pages::{ask, language, model};

thread_local! {
    static SHELF: RefCell<Option<Shelf<HeroBuild>>> = const { RefCell::new(None) };
}

/// Runs `f` on the builds. `None` before they are read.
fn on_shelf<T>(f: impl FnOnce(&mut Shelf<HeroBuild>) -> T) -> Option<T> {
    SHELF.with(|shelf| shelf.borrow_mut().as_mut().map(f))
}

pub fn build_at(route: &str) -> Option<HeroBuild> {
    match Route::parse(route) {
        Some(Route::HeroBuild(id)) => on_shelf(|shelf| shelf.get(&id).cloned())?,
        _ => None,
    }
}

/// The name of the build a route is about, when it has one.
pub fn name_of(route: &Route) -> Option<String> {
    let Route::HeroBuild(id) = route else {
        return None;
    };
    let name = on_shelf(|shelf| shelf.get(id).map(|build| build.name.clone()))??;
    Some(name).filter(|name| !name.trim().is_empty())
}

fn save(shelf: &Shelf<HeroBuild>) {
    if let Err(reason) = shelf.save() {
        rimelight_platform::log_line(&format!("the hero builds: {reason}"));
        let text = "Your builds could not be saved";
        announce(
            Tone::Danger,
            language().pick(text, "Não foi possível salvar suas builds"),
        );
    }
}

fn show_again(ui: &AppWindow) {
    let global = ui.global::<HeroBuilds>();
    global.set_revision(global.get_revision().wrapping_add(1));
}

pub fn change(ui: &AppWindow, route: &str, f: impl FnOnce(&mut HeroBuild)) {
    let Some(Route::HeroBuild(id)) = Route::parse(route) else {
        return;
    };
    on_shelf(|shelf| {
        if let Some(build) = shelf.get_mut(&id) {
            f(build);
            save(shelf);
        }
    });
    show_again(ui);
}

fn open(ui: &AppWindow, route: &Route) {
    ui.global::<Companion>().invoke_open(route.path().into());
}

fn put(ui: &AppWindow, build: HeroBuild) {
    let id = on_shelf(|shelf| {
        let id = shelf.put(build);
        save(shelf);
        id
    });
    show_again(ui);
    if let Some(id) = id {
        open(ui, &Route::HeroBuild(id));
    }
}

/// Reads the builds in `folder` and answers the pages. `renamed` runs when the name of a build changes.
pub fn start(ui: &AppWindow, folder: &Path, renamed: impl Fn() + 'static) {
    SHELF.with(|shelf| *shelf.borrow_mut() = Some(Shelf::load(folder)));
    let global = ui.global::<HeroBuilds>();
    global.on_all(|_| model(ask(all)));
    global.on_view(|route, _| {
        build_at(&route).map_or_else(HeroBuildSheet::default, |build| {
            ask(|c, l| sheet(c.library.crusade(), l, &build))
        })
    });

    let weak = ui.as_weak();
    global.on_create(move || {
        if let Some(ui) = weak.upgrade() {
            let mut build = HeroBuild::new(language().pick("New build", "Nova build"));
            // With one hero to pick from, it is picked.
            let only = ask(|c, _| match c.library.crusade().heroes.as_slice() {
                [hero] => Some(hero.id.clone()),
                _ => None,
            });
            if let Some(hero) = only {
                build.set_hero(&hero);
            }
            put(&ui, build);
        }
    });

    let changes = {
        let weak = ui.as_weak();
        Rc::new(move |route: &str, f: &dyn Fn(&mut HeroBuild)| {
            if let Some(ui) = weak.upgrade() {
                change(&ui, route, f);
            }
        })
    };
    let set = changes.clone();
    global.on_rename(move |route, name| {
        set(&route, &|build| build.name = name.to_string());
        renamed();
    });
    let set = changes.clone();
    global.on_set_hero(move |route, hero| set(&route, &|build| build.set_hero(&hero)));
    let set = changes.clone();
    global.on_set_level(move |route, level| {
        if let Ok(level) = level.parse() {
            set(&route, &|build| build.level = level);
        }
    });
    let set = changes.clone();
    global.on_pick(move |route, slot, ability| {
        let slot = usize::try_from(slot).unwrap_or_default();
        let one = Some(ability.to_string()).filter(|a| !a.is_empty());
        set(&route, &|build| match slot {
            BASICS => build.ultimate = one.clone(),
            slot if slot > BASICS => build.taler = one.clone(),
            slot => build.set_basic(slot, &ability),
        });
    });
    let set = changes;
    global.on_modify(move |route, slot, category, modifier| {
        let slot = usize::try_from(slot).unwrap_or_default();
        let category = usize::try_from(category).ok();
        if let Some(category) = category.and_then(|c| Category::ALL.get(c)) {
            set(&route, &|build| {
                build.set_modifier(slot, *category, &modifier)
            });
        }
    });

    let weak = ui.as_weak();
    global.on_open_tree(move |route| {
        if let Some(ui) = weak.upgrade() {
            crate::tree::open(&ui, &route);
        }
    });
    let weak = ui.as_weak();
    global.on_duplicate(move |route| {
        if let (Some(ui), Some(build)) = (weak.upgrade(), build_at(&route)) {
            let name = language()
                .pick("{} (copy)", "{} (cópia)")
                .replace("{}", &build.name);
            let copy = HeroBuild {
                id: HeroBuild::new("").id,
                name,
                ..build
            };
            put(&ui, copy);
        }
    });
    let weak = ui.as_weak();
    global.on_remove(move |route| {
        if let Some(Route::HeroBuild(id)) = Route::parse(&route) {
            on_shelf(|shelf| {
                shelf.remove(&id);
                save(shelf);
            });
            if let Some(ui) = weak.upgrade() {
                show_again(&ui);
                open(&ui, &Route::HeroBuilds);
                crate::tree::show_again();
            }
        }
    });
}

fn all(content: &Content, language: Language) -> Vec<TableDataRow> {
    let crusade = content.library.crusade();
    let row = |build: &HeroBuild| {
        let hero = build.hero.as_deref().and_then(|h| crusade.hero(h));
        let state = match build.finished(crusade) {
            true => language.pick("Finished", "Completa"),
            false => language.pick("Not finished", "Incompleta"),
        };
        let cells: [SharedString; 4] = [
            build.name.as_str().into(),
            hero.map_or("", |h| h.name.get(language)).into(),
            build.level.to_string().into(),
            state.into(),
        ];
        TableDataRow {
            id: build.id.as_str().into(),
            cells: model(cells.to_vec()),
            icon: Route::HeroBuilds.icon(None).into(),
            ..Default::default()
        }
    };
    on_shelf(|shelf| shelf.all.iter().map(row).collect()).unwrap_or_default()
}

fn option(value: &str, label: &str) -> SelectItem {
    SelectItem {
        value: value.into(),
        label: label.into(),
        ..Default::default()
    }
}

/// What goes after a number of a stat with this unit.
pub fn suffix(unit: &str) -> &'static str {
    match unit {
        "percent" => "%",
        "seconds" => " s",
        "meters" => " m",
        "meters_per_second" => " m/s",
        _ => "",
    }
}

fn sheet(crusade: &Crusade, language: Language, build: &HeroBuild) -> HeroBuildSheet {
    let hero = build.hero.as_deref().and_then(|h| crusade.hero(h));
    let heroes = crusade.heroes.iter();
    let heroes = heroes.map(|h| option(&h.id, h.name.get(language)));
    let levels = hero.into_iter().flat_map(|h| &h.tiers).map(|tier| {
        let label = format!(
            "{} {} · {} {} · {}",
            language.pick("Level", "Nível"),
            tier.level,
            language.pick("Tier", "Tier"),
            tier.tier,
            tier.title.get(language),
        );
        option(&tier.level.to_string(), &label)
    });
    let picks = hero.map_or_else(Vec::new, |hero| picks(crusade, language, hero, build));
    let stats = crusade.stats.iter().map(|stat| {
        let unit = suffix(&stat.unit);
        StatView {
            name: stat.name.get(language).into(),
            value: format!("{}{unit}", stat.value).into(),
        }
    });
    let tree = &crusade.tree;
    let spent = tree.connected(&build.passives).len();
    let passives = match tree.nodes.is_empty() {
        true => String::new(),
        false => format!("{spent} / {}", build.points(crusade)),
    };
    HeroBuildSheet {
        passives: passives.into(),
        known: true,
        name: build.name.as_str().into(),
        hero: build.hero.as_deref().unwrap_or_default().into(),
        level: build.level.to_string().into(),
        heroes: model(heroes.collect()),
        levels: model(levels.collect()),
        picks: model(picks),
        stats: model(stats.collect()),
    }
}

/// The six places of a build, in the order `HeroBuilds.pick` counts them.
fn picks(crusade: &Crusade, language: Language, hero: &Hero, build: &HeroBuild) -> Vec<PickView> {
    let tier = hero.tier_at(build.level);
    let view = |title: String, slot: Slot, chosen: Option<&String>| {
        let ability = chosen.and_then(|id| crusade.ability(id));
        let options = crusade.choices(&hero.id, slot).map(|a| {
            let mut item = option(&a.id, &label(crusade, language, a));
            item.disabled = a.tier > tier;
            item
        });
        PickView {
            title: title.into(),
            value: chosen.map(String::as_str).unwrap_or_default().into(),
            options: model(options.collect()),
            detail: ability
                .map(|a| detail(crusade, language, a))
                .unwrap_or_default()
                .into(),
            description: ability.map_or("", |a| a.description.get(language)).into(),
            locked: ability.is_some_and(|a| a.tier > tier),
            modifiers: model(Vec::new()),
        }
    };
    let basic = language.pick("Basic ability", "Habilidade básica");
    let mut out: Vec<PickView> = build
        .basics
        .iter()
        .enumerate()
        .map(|(n, pick)| {
            let mut shown = view(
                format!("{basic} {}", n + 1),
                Slot::Basic,
                pick.ability.as_ref(),
            );
            if let Some(ability) = pick.ability.as_deref().and_then(|a| crusade.ability(a)) {
                let modifiers = Category::ALL.map(|category| {
                    let chosen = pick.modifiers.get(category.id());
                    let options = ability
                        .modifiers
                        .iter()
                        .filter(|m| m.category == category && !m.retired)
                        .map(|m| option(&m.id, m.name.get(language)));
                    let one = chosen.and_then(|id| ability.modifiers.iter().find(|m| &m.id == id));
                    ModifierView {
                        label: category.label(language).into(),
                        value: chosen.map(String::as_str).unwrap_or_default().into(),
                        options: model(options.collect()),
                        description: one.map_or("", |m| m.description.get(language)).into(),
                    }
                });
                shown.modifiers = model(modifiers.to_vec());
            }
            shown
        })
        .collect();
    let ultimate = language.pick("Ultimate ability", "Habilidade suprema");
    out.push(view(
        ultimate.to_owned(),
        Slot::Ultimate,
        build.ultimate.as_ref(),
    ));
    let taler = language.pick("Taler ability", "Habilidade Taler");
    out.push(view(taler.to_owned(), Slot::Taler, build.taler.as_ref()));
    out
}

/// The archetype, and for a basic ability the tier that unlocks it.
fn detail(crusade: &Crusade, language: Language, ability: &Ability) -> String {
    let archetype = crusade.archetype(ability, language);
    match ability.slot {
        Slot::Basic => format!("{archetype} · Tier {}", ability.tier),
        Slot::Ultimate | Slot::Taler => archetype.to_owned(),
    }
}

fn label(crusade: &Crusade, language: Language, ability: &Ability) -> String {
    format!(
        "{} · {}",
        ability.name.get(language),
        detail(crusade, language, ability)
    )
}
