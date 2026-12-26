//! The addresses of the app's pages, and the rail and side bar that lead to them. A side bar row is there once its page works, and
//! a Tale that isn't designed yet has one page that says so.

use companion_core::Language;
use companion_core::pack::Library;
use rimelight_shell::routes;

mod pages;

pub use pages::SITE;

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

    /// Its place in the table.
    fn entry(self) -> Option<&'static routes::Area> {
        SITE.areas.iter().find(|entry| entry.id == self.id())
    }

    pub fn title(self, language: Language) -> &'static str {
        let title = self.entry().map_or("", |entry| entry.title);
        match self {
            Self::Home => language.pick(title, "Início"),
            _ => title,
        }
    }

    pub fn icon(self) -> &'static str {
        self.entry().map_or("", |entry| entry.icon)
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
    /// The player's own Grand Crusade hero builds.
    HeroBuilds,
    /// One of them, by its id.
    HeroBuild(String),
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
    /// The title the table gives the page, in `language`.
    fn listed_title(&self, language: Language) -> &'static str {
        SITE.find(&self.path())
            .map_or("", |page| language.pick(page.title, page.extra))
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
            Self::HeroBuilds | Self::HeroBuild(_) => Some(Area::GrandCrusade),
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
            Self::Version(_, version) => format!("{} {version}", self.listed_title(language)),
            Self::Author(_, name) => name.clone(),
            Self::Later(area) => area.title(language).to_owned(),
            Self::List(address) => library
                .and_then(|l| l.list(language, address))
                .map_or_else(|| address.clone(), |list| list.plural.clone()),
            Self::Page(address) => library
                .and_then(|l| l.page(language, address))
                .map_or_else(|| address.clone(), |hit| hit.page.name.clone()),
            route => route.listed_title(language).to_owned(),
        }
    }

    pub fn icon(&self, library: Option<&Library>) -> &'static str {
        match self {
            Self::List(address) | Self::Page(address) => library
                .zip(address.split('/').next())
                .and_then(|(library, list)| library.list(Language::English, list))
                .map_or("file-text", |list| kind_icon(&list.kind)),
            route => SITE
                .find(&route.path())
                .map_or("file-text", |page| page.icon),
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
            Self::HeroBuild(_) => above(Self::HeroBuilds),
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
            | Self::MyDecks
            | Self::HeroBuilds => {}
        }
        out.push((self.title(library, language), self.clone()));
        out
    }
}

/// The side bar of an area: its rows in the table.
pub fn side_bar(area: Area, language: Language) -> Vec<Row> {
    SITE.rows(area.id())
        .filter_map(|page| {
            Some(Row {
                label: language.pick(page.title, page.extra).to_owned(),
                icon: page.icon,
                route: Route::parse(page.path)?,
            })
        })
        .collect()
}

/// The row of the side bar that `route` is under.
pub fn selected_row(rows: &[Row], route: &Route, library: Option<&Library>) -> Option<usize> {
    let find = |wanted: &Route| rows.iter().position(|row| row.route == *wanted);
    match route {
        Route::Version(area, _) => find(&Route::Notes(*area)),
        Route::Deck(_) => find(&Route::MyDecks),
        Route::HeroBuild(_) => find(&Route::HeroBuilds),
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
    use companion_core::fixtures::library;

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
            "/grand-crusade/my-builds",
            "/grand-crusade/my-builds/18f",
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
    fn the_table_and_the_addresses_agree() {
        assert_eq!(SITE.problems(), Vec::<String>::new());
        for page in SITE.pages {
            let path = page
                .path
                .replace(":list", "items")
                .replace("*address", "items/apple")
                .replace(":version", "1.2.0")
                .replace(":address", "bcdf2345")
                .replace(":name", "Ana")
                .replace(":id", "18f");
            let route = Route::parse(&path).expect(page.path);
            assert_eq!(SITE.find(&route.path()).map(|p| p.path), Some(page.path));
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
