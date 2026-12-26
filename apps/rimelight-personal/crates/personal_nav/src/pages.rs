//! Personal's pages. Admin has only the pages Personal needs (single user): asset tags, and the audit log.

use rimelight_shell::routes::{Area, Page};

use crate::Route;

rimelight_shell::pages! {
    /// Every page of the app, and the areas of its rail.
    pub const SITE: SiteMap<()> for Route, areas: &[
        Area::new("home", "Home", "house"),
        Area::new("finances", "Finances", "wallet"),
        Area::new("projects", "Projects", "folder-kanban"),
        Area::new("housing", "Housing", "warehouse"),
        Area::new("health", "Health & Fitness", "activity"),
        Area::new("music", "Music", "music"),
        Area::new("watchlist", "Watchlist", "film"),
        Area::new("admin", "Admin", "shield"),
    ];
    // Home
    Page::new("/", "Dashboard", "layout-dashboard").in_area("home").in_section("Personal") => Dashboard,
    Page::new("/mail", "Mail", "mail").in_area("home").in_section("Personal") => Mail,
    Page::new("/calendar", "Calendar", "calendar-days").in_area("home").in_section("Personal") => Calendar,
    Page::new("/tasks", "Tasks", "list-checks").in_area("home").in_section("Personal") => Tasks,
    Page::new("/notebook", "Notebook", "notebook-pen").in_area("home").in_section("Personal") => Notebook,
    Page::new("/canvas", "Canvas", "presentation").in_area("home").in_section("Personal") => Canvas,
    Page::new("/assets", "Assets", "folder-open").in_area("home").in_section("Personal") => Assets,
    Page::new("/habits", "Habits", "circle-check").in_area("home").in_section("Lifestyle") => Habits,
    // One canvas. It has no row of its own: the Canvas row stays highlighted.
    Page::new("/canvas/:id", "Canvas", "presentation").in_area("home").under("/canvas") => CanvasById(id) [id],
    // Finances
    Page::new("/finances", "Overview", "wallet").in_area("finances") => Finances,
    Page::new("/finances/transactions", "Transactions", "receipt").in_area("finances") => FinancesTransactions,
    Page::new("/finances/accounts", "Accounts", "landmark").in_area("finances") => FinancesAccounts,
    Page::new("/finances/incomes", "Incomes", "arrow-down-left").in_area("finances") => FinancesIncomes,
    Page::new("/finances/bills", "Bills", "credit-card").in_area("finances") => FinancesBills,
    Page::new("/finances/budgets", "Budgets", "chart-pie").in_area("finances") => FinancesBudgets,
    Page::new("/finances/debts", "Debts & Loans", "scale").in_area("finances") => FinancesDebts,
    Page::new("/finances/wishlist", "Wishlist", "gift").in_area("finances") => FinancesWishlist,
    // Projects
    Page::new("/projects", "Projects", "folder-kanban").in_area("projects") => Projects,
    // Housing
    Page::new("/housing", "Overview", "warehouse").in_area("housing") => Housing,
    Page::new("/housing/pets", "Pets", "heart").in_area("housing") => HousingPets,
    Page::new("/housing/groceries", "Groceries", "shopping-cart").in_area("housing") => HousingGroceries,
    Page::new("/housing/wishlist", "Wishlist", "sparkles").in_area("housing") => HousingWishlist,
    // Health
    Page::new("/health", "Overview", "activity").in_area("health") => Health,
    Page::new("/health/fasting", "Fasting", "timer").in_area("health") => HealthFasting,
    Page::new("/health/workouts", "Workouts & Mobility", "dumbbell").in_area("health") => HealthWorkouts,
    Page::new("/health/measurements", "Measurements", "scale").in_area("health") => HealthMeasurements,
    // Music
    Page::new("/music", "Overview", "music").in_area("music") => Music,
    Page::new("/music/piano", "Piano", "music-2").in_area("music") => MusicPiano,
    Page::new("/music/guitar", "Guitar", "disc").in_area("music") => MusicGuitar,
    Page::new("/music/dj", "DJ Sets", "radio").in_area("music") => MusicDj,
    // Watchlist
    Page::new("/watchlist", "All Media", "film").in_area("watchlist") => Watchlist,
    Page::new("/watchlist/movies", "Movies", "film").in_area("watchlist") => WatchlistMovies,
    Page::new("/watchlist/series", "TV Series", "tv").in_area("watchlist") => WatchlistSeries,
    Page::new("/watchlist/books", "Books", "book-open").in_area("watchlist") => WatchlistBooks,
    // Admin
    Page::new("/admin/asset-tags", "Asset tags", "tag").in_area("admin").in_section("Assets") => AdminAssetTags,
    Page::new("/admin/audit", "Audit log", "scroll-text").in_area("admin").in_section("Security") => AdminAudit,
    // The shell screens, which belong to no area.
    Page::new("/profile", "Profile", "user") => Profile,
    Page::new("/settings", "Settings", "settings") => Settings,
    Page::new("/feedback", "Give Feedback", "message-square") => Feedback,
    Page::new("/report", "Report Issue", "flag") => Report,
}
