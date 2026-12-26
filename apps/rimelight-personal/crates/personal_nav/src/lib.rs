//! The pages of the Rimelight Personal app, as the shared page table ([`rimelight_shell::routes::SiteMap`]). No UI
//! dependency, so the desktop app and these tests read the same data.

mod pages;

pub use pages::SITE;

/// The typed address of every page: one variant for each row of `pages.rs`, holding its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// `/`
    Dashboard,
    /// `/mail`
    Mail,
    /// `/calendar`
    Calendar,
    /// `/tasks`
    Tasks,
    /// `/notebook`
    Notebook,
    /// `/canvas`
    Canvas,
    /// `/assets`
    Assets,
    /// `/habits`
    Habits,
    /// `/canvas/:id`
    CanvasById(String),
    /// `/finances`
    Finances,
    /// `/finances/transactions`
    FinancesTransactions,
    /// `/finances/accounts`
    FinancesAccounts,
    /// `/finances/incomes`
    FinancesIncomes,
    /// `/finances/bills`
    FinancesBills,
    /// `/finances/budgets`
    FinancesBudgets,
    /// `/finances/debts`
    FinancesDebts,
    /// `/finances/wishlist`
    FinancesWishlist,
    /// `/projects`
    Projects,
    /// `/housing`
    Housing,
    /// `/housing/pets`
    HousingPets,
    /// `/housing/groceries`
    HousingGroceries,
    /// `/housing/wishlist`
    HousingWishlist,
    /// `/health`
    Health,
    /// `/health/fasting`
    HealthFasting,
    /// `/health/workouts`
    HealthWorkouts,
    /// `/health/measurements`
    HealthMeasurements,
    /// `/music`
    Music,
    /// `/music/piano`
    MusicPiano,
    /// `/music/guitar`
    MusicGuitar,
    /// `/music/dj`
    MusicDj,
    /// `/watchlist`
    Watchlist,
    /// `/watchlist/movies`
    WatchlistMovies,
    /// `/watchlist/series`
    WatchlistSeries,
    /// `/watchlist/books`
    WatchlistBooks,
    /// `/admin/asset-tags`
    AdminAssetTags,
    /// `/admin/audit`
    AdminAudit,
    /// `/profile`
    Profile,
    /// `/settings`
    Settings,
    /// `/feedback`
    Feedback,
    /// `/report`
    Report,
}

#[cfg(test)]
mod tests {
    use super::SITE;

    fn trail(path: &str) -> Vec<&'static str> {
        SITE.trail(path).iter().map(|page| page.title).collect()
    }

    #[test]
    fn the_table_is_sound() {
        assert_eq!(SITE.problems(), Vec::<String>::new());
    }

    #[test]
    fn areas_are_in_rail_order() {
        let ids: Vec<_> = SITE.areas.iter().map(|area| area.id).collect();
        assert_eq!(
            ids,
            [
                "home",
                "finances",
                "projects",
                "housing",
                "health",
                "music",
                "watchlist",
                "admin",
            ]
        );
    }

    #[test]
    fn home_has_the_personal_and_lifestyle_sections() {
        assert_eq!(SITE.selected_line("home", "/"), Some(1));
        assert_eq!(SITE.selected_line("home", "/assets"), Some(7));
        assert_eq!(SITE.selected_line("home", "/habits"), Some(9));
        assert_eq!(SITE.selected_line("home", "/nope"), None);
    }

    #[test]
    fn a_canvas_is_under_the_canvas_list() {
        assert_eq!(trail("/canvas/7"), ["Canvas", "Canvas"]);
        assert_eq!(
            SITE.selected_line("home", "/canvas/7"),
            SITE.selected_line("home", "/canvas")
        );
    }

    #[test]
    fn unknown_addresses_have_no_page() {
        for path in [
            "/todos",
            "/focus",
            "/admin",
            "/admin/users",
            "/finances/nope",
            "/nope",
        ] {
            assert_eq!(SITE.find(path), None, "{path}");
        }
    }
}

#[cfg(test)]
mod route_tests {
    use super::{Route, SITE};

    #[test]
    fn every_row_reads_back_as_its_route() {
        for page in SITE.pages {
            let path: Vec<_> = page
                .path
                .split('/')
                .map(|part| {
                    if part.starts_with([':', '*']) {
                        "7"
                    } else {
                        part
                    }
                })
                .collect();
            let path = path.join("/");
            assert_eq!(Route::parse(&path).map(|r| r.path()), Some(path));
        }
    }
}
