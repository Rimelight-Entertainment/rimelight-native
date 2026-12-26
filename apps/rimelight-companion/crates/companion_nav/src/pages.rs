//! Companion's pages. The column after the icon is the title in Portuguese.

use rimelight_shell::routes::{self, Page};

use crate::{Area, Route};

rimelight_shell::pages! {
    /// Every page of the app: its title in English and in Portuguese, its icon, its area, the page above it, and the
    /// [`Route`] it is. An area's pages without a `:name` are its side bar, in this order.
    pub const SITE: SiteMap<&'static str> for Route, areas: &[
        routes::Area::new("home", "Home", "house"),
        routes::Area::new("grand-crusade", "Grand Crusade", "shield"),
        routes::Area::new("heartbringer", "Heartbringer", "heart"),
        routes::Area::new("tale-c", "Tale C", "layers"),
        routes::Area::new("tale-r", "Tale R", "flag"),
        routes::Area::new("autobattler", "AutoBattler", "grid-3x3"),
    ];
    Page::with("/", "Home", "house", "Início").in_area("home") => Home,
    Page::with("/estate", "Gathering and estate", "tree-palm", "Coleta e propriedade").in_area("home") => Database(Area::Home),
    Page::with("/notes", "Patch notes", "scroll-text", "Notas de atualização").in_area("home") => Notes(Area::Home),
    Page::with("/overlays", "Overlays", "app-window", "Sobreposições").in_area("home") => Overlays,
    Page::with("/account", "Your account", "user-round", "Sua conta").in_area("home") => Account,
    Page::with("/notes/:version", "Version", "scroll-text", "Versão").in_area("home").under("/notes") => Version(Area::Home, version) [version],
    // A list is in the area of its type, which is known once the content is here.
    Page::with("/db/:list", "List", "file-text", "Lista").under("/estate") => List(list) [list],
    Page::with("/db/*address", "Page", "file-text", "Página").under("/db/:list") => Page(address) [address],
    Page::with("/grand-crusade/database", "Database", "database", "Banco de dados").in_area("grand-crusade") => Database(Area::GrandCrusade),
    Page::with("/grand-crusade/guides", "Guides", "book-open", "Guias").in_area("grand-crusade") => Guides(Area::GrandCrusade),
    Page::with("/grand-crusade/notes", "Patch notes", "scroll-text", "Notas de atualização").in_area("grand-crusade") => Notes(Area::GrandCrusade),
    Page::with("/grand-crusade/my-builds", "My builds", "swords", "Minhas builds").in_area("grand-crusade") => HeroBuilds,
    Page::with("/grand-crusade/my-builds/:id", "Build", "swords", "Build").in_area("grand-crusade").under("/grand-crusade/my-builds") => HeroBuild(id) [id],
    Page::with("/grand-crusade/guides/:address", "Guide", "book-open", "Guia").in_area("grand-crusade").under("/grand-crusade/guides") => Guide(Area::GrandCrusade, address) [address],
    Page::with("/grand-crusade/my-guides/:id", "Guide", "book-open", "Guia").in_area("grand-crusade").under("/grand-crusade/guides") => MyGuide(Area::GrandCrusade, id) [id],
    Page::with("/grand-crusade/authors/:name", "Author", "user-round", "Autor").in_area("grand-crusade").under("/grand-crusade/guides") => Author(Area::GrandCrusade, name) [name],
    Page::with("/grand-crusade/notes/:version", "Version", "scroll-text", "Versão").in_area("grand-crusade").under("/grand-crusade/notes") => Version(Area::GrandCrusade, version) [version],
    // The cards are the only list of this Tale: its row is one of the lists.
    Page::with("/db/cards", "Cards", "layers", "Cartas").in_area("tale-c"),
    Page::with("/tale-c/guides", "Guides", "book-open", "Guias").in_area("tale-c") => Guides(Area::TaleC),
    Page::with("/tale-c/notes", "Patch notes", "scroll-text", "Notas de atualização").in_area("tale-c") => Notes(Area::TaleC),
    Page::with("/tale-c/decks", "Players' decks", "users", "Baralhos dos jogadores").in_area("tale-c") => Builds,
    Page::with("/tale-c/my-decks", "My decks", "book-marked", "Meus baralhos").in_area("tale-c") => MyDecks,
    Page::with("/tale-c/decks/:address", "Deck", "users", "Baralho").in_area("tale-c").under("/tale-c/decks") => Build(address) [address],
    Page::with("/tale-c/my-decks/:id", "Deck", "book-marked", "Baralho").in_area("tale-c").under("/tale-c/my-decks") => Deck(id) [id],
    Page::with("/tale-c/database", "Database", "database", "Banco de dados").under("/db/cards") => Database(Area::TaleC),
    Page::with("/tale-c/guides/:address", "Guide", "book-open", "Guia").in_area("tale-c").under("/tale-c/guides") => Guide(Area::TaleC, address) [address],
    Page::with("/tale-c/my-guides/:id", "Guide", "book-open", "Guia").in_area("tale-c").under("/tale-c/guides") => MyGuide(Area::TaleC, id) [id],
    Page::with("/tale-c/authors/:name", "Author", "user-round", "Autor").in_area("tale-c").under("/tale-c/decks") => Author(Area::TaleC, name) [name],
    Page::with("/tale-c/notes/:version", "Version", "scroll-text", "Versão").in_area("tale-c").under("/tale-c/notes") => Version(Area::TaleC, version) [version],
    Page::with("/heartbringer", "About", "info", "Sobre").in_area("heartbringer") => Later(Area::Heartbringer),
    Page::with("/tale-r", "About", "info", "Sobre").in_area("tale-r") => Later(Area::TaleR),
    Page::with("/autobattler", "About", "info", "Sobre").in_area("autobattler") => Later(Area::AutoBattler),
}
