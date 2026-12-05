//! The rail domains and their sidebar entries: the data behind the Personal shell. The rail lists [`Domain::ALL`] in order;
//! the sidebar lists the entries of the active domain, section headings and route rows. Icons are Lucide names (kebab
//! case) that `rimelight_ui` maps.

use crate::{Entry, Link};

const fn row(label: &'static str, route: &'static str, icon: &'static str) -> Entry {
    Entry::Row(Link { label, route, icon })
}

const fn child(label: &'static str, route: &'static str, icon: &'static str) -> Entry {
    Entry::Child(Link { label, route, icon })
}

const fn heading(title: &'static str) -> Entry {
    Entry::Heading(title)
}

/// Home: the cross-cutting pages, in the "Personal" and "Lifestyle" sections.
pub const HOME: &[Entry] = &[
    heading("Personal"),
    row("Dashboard", "/", "layout-dashboard"),
    row("Mail", "/mail", "mail"),
    row("Calendar", "/calendar", "calendar-days"),
    row("Tasks", "/tasks", "list-checks"),
    row("Notebook", "/notebook", "notebook-pen"),
    row("Canvas", "/canvas", "presentation"),
    child("Assets", "/assets", "folder-open"),
    heading("Lifestyle"),
    row("Habits", "/habits", "circle-check"),
];

/// Finances.
pub const FINANCES: &[Entry] = &[
    row("Overview", "/finances", "wallet"),
    row("Transactions", "/finances/transactions", "receipt"),
    row("Accounts", "/finances/accounts", "landmark"),
    row("Incomes", "/finances/incomes", "arrow-down-left"),
    row("Bills", "/finances/bills", "credit-card"),
    row("Budgets", "/finances/budgets", "chart-pie"),
    row("Debts & Loans", "/finances/debts", "scale"),
    row("Wishlist", "/finances/wishlist", "gift"),
];

/// Projects.
pub const PROJECTS: &[Entry] = &[row("Projects", "/projects", "folder-kanban")];

/// Housing.
pub const HOUSING: &[Entry] = &[
    row("Overview", "/housing", "warehouse"),
    row("Pets", "/housing/pets", "heart"),
    row("Groceries", "/housing/groceries", "shopping-cart"),
    row("Wishlist", "/housing/wishlist", "sparkles"),
];

/// Health & Fitness.
pub const HEALTH: &[Entry] = &[
    row("Overview", "/health", "activity"),
    row("Fasting", "/health/fasting", "timer"),
    row("Workouts & Mobility", "/health/workouts", "dumbbell"),
    row("Measurements", "/health/measurements", "scale"),
];

/// Music.
pub const MUSIC: &[Entry] = &[
    row("Overview", "/music", "music"),
    row("Piano", "/music/piano", "music-2"),
    row("Guitar", "/music/guitar", "disc"),
    row("DJ Sets", "/music/dj", "radio"),
];

/// Watchlist.
pub const WATCHLIST: &[Entry] = &[
    row("All Media", "/watchlist", "film"),
    row("Movies", "/watchlist/movies", "film"),
    row("TV Series", "/watchlist/series", "tv"),
    row("Books", "/watchlist/books", "book-open"),
];

/// Admin: the owner's administration pages, grouped by section as Rimelight Space groups its admin rows. Only the pages
/// Personal needs now are here (single user): asset tags, and the audit log.
pub const ADMIN: &[Entry] = &[
    heading("Assets"),
    row("Asset tags", "/admin/asset-tags", "tag"),
    heading("Security"),
    row("Audit log", "/admin/audit", "scroll-text"),
];
