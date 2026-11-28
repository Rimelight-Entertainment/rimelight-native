//! The rail domains and their sidebar rows: the data behind the Personal shell. The rail lists [`Domain::ALL`] in order;
//! the sidebar lists the rows of the active domain. Icons are Lucide names (kebab case) that `rimelight_ui` maps.

use crate::Link;

const fn link(label: &'static str, route: &'static str, icon: &'static str) -> Link {
    Link { label, route, icon }
}

/// Home: the cross-cutting pages.
pub const HOME: &[Link] = &[
    link("Overview", "/", "layout-dashboard"),
    link("Todos", "/todos", "square-check-big"),
    link("Notes", "/notes", "sticky-note"),
    link("Notebooks", "/notebooks", "notebook"),
    link("Habits", "/habits", "circle-check"),
    link("Focus", "/focus", "timer"),
    link("Inbox", "/inbox", "inbox"),
];

/// Finances.
pub const FINANCES: &[Link] = &[
    link("Overview", "/finances", "wallet"),
    link("Transactions", "/finances/transactions", "receipt"),
    link("Accounts", "/finances/accounts", "landmark"),
    link("Incomes", "/finances/incomes", "arrow-down-left"),
    link("Bills", "/finances/bills", "credit-card"),
    link("Budgets", "/finances/budgets", "chart-pie"),
    link("Debts & Loans", "/finances/debts", "scale"),
    link("Wishlist", "/finances/wishlist", "gift"),
];

/// Projects.
pub const PROJECTS: &[Link] = &[link("Projects", "/projects", "folder-kanban")];

/// Housing.
pub const HOUSING: &[Link] = &[
    link("Overview", "/housing", "warehouse"),
    link("Pets", "/housing/pets", "heart"),
    link("Groceries", "/housing/groceries", "shopping-cart"),
    link("Wishlist", "/housing/wishlist", "sparkles"),
];

/// Health & Fitness.
pub const HEALTH: &[Link] = &[
    link("Overview", "/health", "activity"),
    link("Fasting", "/health/fasting", "timer"),
    link("Workouts & Mobility", "/health/workouts", "dumbbell"),
    link("Measurements", "/health/measurements", "scale"),
];

/// Music.
pub const MUSIC: &[Link] = &[
    link("Overview", "/music", "music"),
    link("Piano", "/music/piano", "music-2"),
    link("Guitar", "/music/guitar", "disc"),
    link("DJ Sets", "/music/dj", "radio"),
];

/// Watchlist.
pub const WATCHLIST: &[Link] = &[
    link("All Media", "/watchlist", "film"),
    link("Movies", "/watchlist/movies", "film"),
    link("TV Series", "/watchlist/series", "tv"),
    link("Books", "/watchlist/books", "book-open"),
];

/// Assets: the storage page.
pub const ASSETS: &[Link] = &[link("Assets", "/storage", "folder-open")];
