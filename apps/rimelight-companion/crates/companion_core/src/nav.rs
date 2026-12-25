//! The addresses of the app's pages, and the rail and side bar that lead to them. A side bar row is there once its page works, and
//! a Tale that isn't designed yet has one page that says so.

use crate::Language;
use crate::pack::Library;

/// A place on the rail: Home, then the five Tales.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Home,
    GrandCrusade,
    Heartbringer,
    TaleC,
    TaleR,
    AutoBattler,
}

/// The types of the world that all Tales share. They are under Home.
const ESTATE: [&str; 6] = [
    "ResourceNode",
    "Recipe",
    "Proficiency",
    "Facility",
    "Research",
    "Expedition",
];

impl Area {
    pub const ALL: [Self; 6] = [
        Self::Home,
        Self::GrandCrusade,
        Self::Heartbringer,
        Self::TaleC,
        Self::TaleR,
        Self::AutoBattler,
    ];

    /// Its part of an address, which is also how it is saved.
    pub fn id(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::GrandCrusade => "grand-crusade",
            Self::Heartbringer => "heartbringer",
            Self::TaleC => "tale-c",
            Self::TaleR => "tale-r",
            Self::AutoBattler => "autobattler",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|area| area.id() == id)
    }

    pub fn title(self, language: Language) -> &'static str {
        match self {
            Self::Home => language.pick("Home", "Início"),
            Self::GrandCrusade => "Grand Crusade",
            Self::Heartbringer => "Heartbringer",
            Self::TaleC => "Tale C",
            Self::TaleR => "Tale R",
            Self::AutoBattler => "AutoBattler",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Home => "house",
            Self::GrandCrusade => "shield",
            Self::Heartbringer => "heart",
            Self::TaleC => "layers",
            Self::TaleR => "flag",
            Self::AutoBattler => "grid-3x3",
        }
    }

    /// Where the things of a type are shown.
    pub fn of_kind(kind: &str) -> Self {
        match kind {
            "Card" => Self::TaleC,
            kind if ESTATE.contains(&kind) => Self::Home,
            _ => Self::GrandCrusade,
        }
    }

    /// The page its place on the rail opens: the first row of its side bar.
    pub fn first(self, language: Language) -> Route {
        side_bar(self, language).swap_remove(0).route
    }

    /// Whether the app has more to show for it than a page that says it comes later.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Home | Self::GrandCrusade | Self::TaleC)
    }
}

/// The Lucide icon of a type.
pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "Item" => "package",
        "Hero" => "user-round",
        "Monster" => "bug",
        "Zone" => "map",
        "Card" => "layers",
        "Character" => "user",
        "Currency" => "hand-coins",
        "BattlePass" => "ticket",
        "ResourceNode" => "tree-palm",
        "Recipe" => "clipboard-list",
        "Proficiency" => "graduation-cap",
        "Facility" => "warehouse",
        "Research" => "sparkles",
        "Expedition" => "compass",
        "Tale" => "book-open",
        "Page" => "file-text",
        "Point" => "map-pin",
        "Team" => "users",
        _ => "tag",
    }
}

/// A page of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    /// The lists of an area. For Home these are gathering and the estate.
    Database(Area),
    /// One list: `/db/items`.
    List(String),
    /// One page of a list: `/db/items/copper-ore`.
    Page(String),
    Notes(Area),
    Version(Area, String),
    /// The decks that players share.
    Builds,
    /// One of them, by its address.
    Build(String),
    /// The guides of a Tale.
    Guides(Area),
    /// A shared one, by its address.
    Guide(Area, String),
    /// One of the player's own, by its id.
    MyGuide(Area, String),
    /// A player who shares, by the public name.
    Author(Area, String),
    /// The player's account.
    Account,
    /// The small windows over the game.
    Overlays,
    /// The player's own decks.
    MyDecks,
    /// One of them, by its id.
    Deck(String),
    /// A Tale that comes later.
    Later(Area),
}

/// A row of the side bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: String,
    pub icon: &'static str,
    pub route: Route,
}

impl Route {
    pub fn parse(path: &str) -> Option<Self> {
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        let area = parts.first().and_then(|id| Area::from_id(id));
        let tale = area.filter(|area| *area != Area::Home);
        Some(match (parts.as_slice(), tale) {
            ([""], _) => Self::Home,
            (["estate"], _) => Self::Database(Area::Home),
            (["notes"], _) => Self::Notes(Area::Home),
            (["notes", version], _) => Self::Version(Area::Home, (*version).to_owned()),
            (["db", list], _) => Self::List((*list).to_owned()),
            (["db", list, page], _) => Self::Page(format!("{list}/{page}")),
            (["account"], _) => Self::Account,
            (["overlays"], _) => Self::Overlays,
            (["tale-c", "decks"], _) => Self::Builds,
            (["tale-c", "decks", address], _) => Self::Build((*address).to_owned()),
            (["tale-c", "my-decks"], _) => Self::MyDecks,
            (["tale-c", "my-decks", id], _) => Self::Deck((*id).to_owned()),
            ([_], Some(area)) if !area.is_open() => Self::Later(area),
            ([_, "database"], Some(area)) if area.is_open() => Self::Database(area),
            ([_, "guides"], Some(area)) if area.is_open() => Self::Guides(area),
            ([_, "guides", address], Some(area)) if area.is_open() => {
                Self::Guide(area, (*address).to_owned())
            }
            ([_, "my-guides", id], Some(area)) if area.is_open() => {
                Self::MyGuide(area, (*id).to_owned())
            }
            ([_, "authors", name], Some(area)) if area.is_open() => {
                Self::Author(area, (*name).to_owned())
            }
            ([_, "notes"], Some(area)) if area.is_open() => Self::Notes(area),
            ([_, "notes", version], Some(area)) if area.is_open() => {
                Self::Version(area, (*version).to_owned())
            }
            _ => return None,
        })
    }

    pub fn path(&self) -> String {
        let tale = |area: &Area| match area {
            Area::Home => String::new(),
            area => format!("/{}", area.id()),
        };
        match self {
            Self::Home => "/".to_owned(),
            Self::Database(Area::Home) => "/estate".to_owned(),
            Self::Database(area) => format!("{}/database", tale(area)),
            Self::List(address) | Self::Page(address) => format!("/db/{address}"),
            Self::Notes(area) => format!("{}/notes", tale(area)),
            Self::Version(area, version) => format!("{}/notes/{version}", tale(area)),
            Self::Account => "/account".to_owned(),
            Self::Overlays => "/overlays".to_owned(),
            Self::Builds => format!("{}/decks", tale(&Area::TaleC)),
            Self::Build(address) => format!("{}/decks/{address}", tale(&Area::TaleC)),
            Self::Guides(area) => format!("{}/guides", tale(area)),
            Self::Guide(area, address) => format!("{}/guides/{address}", tale(area)),
            Self::MyGuide(area, id) => format!("{}/my-guides/{id}", tale(area)),
            Self::Author(area, name) => format!("{}/authors/{name}", tale(area)),
            Self::MyDecks => format!("{}/my-decks", tale(&Area::TaleC)),
            Self::Deck(id) => format!("{}/my-decks/{id}", tale(&Area::TaleC)),
            Self::Later(area) => tale(area),
        }
    }

    /// The area the page belongs to. A list belongs where its type does, which is known once the content is here.
    pub fn area(&self, library: Option<&Library>) -> Option<Area> {
        match self {
            Self::Home | Self::Account | Self::Overlays => Some(Area::Home),
            Self::Database(area)
            | Self::Notes(area)
            | Self::Version(area, _)
            | Self::Guides(area)
            | Self::Guide(area, _)
            | Self::MyGuide(area, _)
            | Self::Author(area, _)
            | Self::Later(area) => Some(*area),
            Self::Builds | Self::Build(_) | Self::MyDecks | Self::Deck(_) => Some(Area::TaleC),
            Self::List(address) | Self::Page(address) => {
                let list = address.split('/').next()?;
                let list = library?.list(Language::English, list)?;
                Some(Area::of_kind(&list.kind))
            }
        }
    }

    /// Its title. The names of decks and guides aren't known here.
    pub fn title(&self, library: Option<&Library>, language: Language) -> String {
        match self {
            Self::Home => Area::Home.title(language).to_owned(),
            Self::Database(area) => database_label(*area, language).to_owned(),
            Self::Notes(_) => notes_label(language).to_owned(),
            Self::Version(_, version) => {
                format!("{} {version}", language.pick("Version", "Versão"))
            }
            Self::Account => account_label(language).to_owned(),
            Self::Overlays => overlays_label(language).to_owned(),
            Self::Builds => builds_label(language).to_owned(),
            Self::Guides(_) => guides_label(language).to_owned(),
            Self::Guide(..) | Self::MyGuide(..) => language.pick("Guide", "Guia").to_owned(),
            Self::Author(_, name) => name.clone(),
            Self::MyDecks => my_decks_label(language).to_owned(),
            Self::Deck(_) | Self::Build(_) => language.pick("Deck", "Baralho").to_owned(),
            Self::Later(area) => area.title(language).to_owned(),
            Self::List(address) => library
                .and_then(|l| l.list(language, address))
                .map_or_else(|| address.clone(), |list| list.plural.clone()),
            Self::Page(address) => library
                .and_then(|l| l.page(language, address))
                .map_or_else(|| address.clone(), |hit| hit.page.name.clone()),
        }
    }

    pub fn icon(&self, library: Option<&Library>) -> &'static str {
        match self {
            Self::Home => Area::Home.icon(),
            Self::Database(area) => database_icon(*area),
            Self::Notes(_) | Self::Version(..) => "scroll-text",
            Self::Account | Self::Author(..) => "user-round",
            Self::Overlays => "app-window",
            Self::Guides(_) | Self::Guide(..) | Self::MyGuide(..) => "book-open",
            Self::Builds | Self::Build(_) => "users",
            Self::MyDecks | Self::Deck(_) => "book-marked",
            Self::Later(area) => area.icon(),
            Self::List(address) | Self::Page(address) => library
                .zip(address.split('/').next())
                .and_then(|(library, list)| library.list(Language::English, list))
                .map_or("file-text", |list| kind_icon(&list.kind)),
        }
    }

    /// The pages above this one, from the area down, and this one last. An area leads to its first page.
    pub fn crumbs(&self, library: Option<&Library>, language: Language) -> Vec<(String, Route)> {
        let area = self.area(library);
        let mut out = Vec::new();
        if let Some(area) = area {
            out.push((area.title(language).to_owned(), area.first(language)));
        }
        let mut above = |route: Self| {
            let title = route.title(library, language);
            out.push((title, route));
        };
        match self {
            Self::Home | Self::Later(_) => return out,
            Self::Version(area, _) => above(Self::Notes(*area)),
            Self::Build(_) | Self::Author(Area::TaleC, _) => above(Self::Builds),
            Self::Guide(area, _) | Self::MyGuide(area, _) | Self::Author(area, _) => {
                above(Self::Guides(*area));
            }
            Self::Deck(_) => above(Self::MyDecks),
            Self::List(_) | Self::Page(_) => {
                // The cards are the only list of their Tale, so there is no page of lists above them.
                if let Some(area) = area.filter(|area| *area != Area::TaleC) {
                    above(Self::Database(area));
                }
                if let Self::Page(address) = self
                    && let Some((list, _)) = address.split_once('/')
                {
                    above(Self::List(list.to_owned()));
                }
            }
            Self::Database(_)
            | Self::Notes(_)
            | Self::Guides(_)
            | Self::Builds
            | Self::Account
            | Self::Overlays
            | Self::MyDecks => {}
        }
        out.push((self.title(library, language), self.clone()));
        out
    }
}

fn database_label(area: Area, language: Language) -> &'static str {
    match area {
        Area::Home => language.pick("Gathering and estate", "Coleta e propriedade"),
        _ => language.pick("Database", "Banco de dados"),
    }
}

fn database_icon(area: Area) -> &'static str {
    match area {
        Area::Home => "tree-palm",
        _ => "database",
    }
}

fn builds_label(language: Language) -> &'static str {
    language.pick("Players' decks", "Baralhos dos jogadores")
}

fn guides_label(language: Language) -> &'static str {
    language.pick("Guides", "Guias")
}

fn overlays_label(language: Language) -> &'static str {
    language.pick("Overlays", "Sobreposições")
}

fn account_label(language: Language) -> &'static str {
    language.pick("Your account", "Sua conta")
}

fn my_decks_label(language: Language) -> &'static str {
    language.pick("My decks", "Meus baralhos")
}

fn notes_label(language: Language) -> &'static str {
    language.pick("Patch notes", "Notas de atualização")
}

/// The side bar of an area.
pub fn side_bar(area: Area, language: Language) -> Vec<Row> {
    let row = |label: &str, icon, route| Row {
        label: label.to_owned(),
        icon,
        route,
    };
    let database = row(
        database_label(area, language),
        database_icon(area),
        Route::Database(area),
    );
    let notes = row(notes_label(language), "scroll-text", Route::Notes(area));
    let guides = Route::Guides(area);
    let guides = row(guides_label(language), guides.icon(None), guides);
    match area {
        Area::Home => vec![
            row(area.title(language), area.icon(), Route::Home),
            database,
            notes,
            row(
                overlays_label(language),
                Route::Overlays.icon(None),
                Route::Overlays,
            ),
            row(
                account_label(language),
                Route::Account.icon(None),
                Route::Account,
            ),
        ],
        Area::GrandCrusade => vec![database, guides, notes],
        Area::TaleC => {
            let cards = language.pick("Cards", "Cartas");
            vec![
                row(cards, area.icon(), Route::List("cards".to_owned())),
                guides,
                notes,
                row(
                    builds_label(language),
                    Route::Builds.icon(None),
                    Route::Builds,
                ),
                row(
                    my_decks_label(language),
                    Route::MyDecks.icon(None),
                    Route::MyDecks,
                ),
            ]
        }
        Area::Heartbringer | Area::TaleR | Area::AutoBattler => {
            let about = language.pick("About", "Sobre");
            vec![row(about, "info", Route::Later(area))]
        }
    }
}

/// The row of the side bar that `route` is under.
pub fn selected_row(rows: &[Row], route: &Route, library: Option<&Library>) -> Option<usize> {
    let find = |wanted: &Route| rows.iter().position(|row| row.route == *wanted);
    match route {
        Route::Version(area, _) => find(&Route::Notes(*area)),
        Route::Deck(_) => find(&Route::MyDecks),
        Route::Build(_) | Route::Author(Area::TaleC, _) => find(&Route::Builds),
        Route::Guide(area, _) | Route::MyGuide(area, _) | Route::Author(area, _) => {
            find(&Route::Guides(*area))
        }
        Route::List(address) | Route::Page(address) => {
            let list = address.split('/').next().unwrap_or_default();
            find(&Route::List(list.to_owned())).or_else(|| {
                let area = route.area(library)?;
                find(&Route::Database(area))
            })
        }
        route => find(route),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::tests::library;

    #[test]
    fn every_address_reads_back() {
        let routes = [
            "/",
            "/estate",
            "/notes",
            "/notes/1.2.0",
            "/db/items",
            "/db/items/apple",
            "/grand-crusade/database",
            "/grand-crusade/notes/1.2.0",
            "/tale-c/notes",
            "/account",
            "/tale-c/decks",
            "/tale-c/decks/bcdf2345",
            "/tale-c/authors/João B",
            "/tale-c/guides",
            "/grand-crusade/guides/bcdf2345",
            "/grand-crusade/my-guides/18f",
            "/grand-crusade/authors/Ana",
            "/tale-c/my-decks",
            "/tale-c/my-decks/18f",
            "/heartbringer",
        ];
        for path in routes {
            assert_eq!(Route::parse(path).map(|r| r.path()).as_deref(), Some(path));
        }
        for path in [
            "/home",
            "/heartbringer/notes",
            "/grand-crusade",
            "/db",
            "/tale-r/my-decks",
            "/x",
        ] {
            assert_eq!(Route::parse(path), None, "{path}");
        }
        for area in Area::ALL {
            assert_eq!(Area::from_id(area.id()), Some(area));
            for row in side_bar(area, Language::English) {
                assert_eq!(Route::parse(&row.route.path()), Some(row.route));
            }
        }
    }

    #[test]
    fn a_page_belongs_to_the_area_of_its_type() {
        let library = library();
        let under = |path: &str| {
            let route = Route::parse(path).expect("a route");
            let area = route.area(Some(&library)).expect("an area");
            let rows = side_bar(area, Language::English);
            let row = selected_row(&rows, &route, Some(&library)).expect("a row");
            let crumbs = route.crumbs(Some(&library), Language::English);
            let crumbs: Vec<String> = crumbs.into_iter().map(|(label, _)| label).collect();
            (area, rows[row].label.clone(), crumbs.join(" / "))
        };
        assert_eq!(
            under("/db/items/apple"),
            (
                Area::GrandCrusade,
                "Database".to_owned(),
                "Grand Crusade / Database / Items / Red Apple".to_owned()
            )
        );
        assert_eq!(
            under("/db/recipes"),
            (
                Area::Home,
                "Gathering and estate".to_owned(),
                "Home / Gathering and estate / Recipes".to_owned()
            )
        );
        assert_eq!(
            under("/db/cards/ace"),
            (
                Area::TaleC,
                "Cards".to_owned(),
                "Tale C / Cards / Ace".to_owned()
            )
        );
        assert_eq!(under("/tale-c/notes/1.2.0").1, "Patch notes");
        assert_eq!(under("/account").1, "Your account");
        assert_eq!(under("/overlays").1, "Overlays");
        assert_eq!(
            under("/tale-c/authors/Ana").2,
            "Tale C / Players' decks / Ana"
        );
        assert_eq!(
            under("/grand-crusade/my-guides/18f"),
            (
                Area::GrandCrusade,
                "Guides".to_owned(),
                "Grand Crusade / Guides / Guide".to_owned()
            )
        );
        assert_eq!(
            under("/tale-c/my-decks/18f"),
            (
                Area::TaleC,
                "My decks".to_owned(),
                "Tale C / My decks / Deck".to_owned()
            )
        );
    }
}
