//! Navigation for the Rimelight Personal app: the left rail's domains and each domain's sidebar rows, as data.
//!
//! The rail lists [`Domain::ALL`] in order. The sidebar lists [`Domain::rows`] for the active domain, and each row names
//! the route it opens and its Lucide icon. The functions here decide what the shell shows: which rail domain a route
//! belongs to, the page title, and the breadcrumbs (Area > Page). No UI dependency, so the desktop shell and these tests
//! read the same data.

mod tree;

/// One sidebar row: a label, the route it opens, and its Lucide icon name (kebab case, as in `lucide-static`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    pub label: &'static str,
    pub route: &'static str,
    pub icon: &'static str,
}

/// A left-rail domain. Its rows are the sidebar while it is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Domain {
    Home,
    Finances,
    Projects,
    Housing,
    Health,
    Music,
    Watchlist,
    Assets,
}

impl Domain {
    /// The domains in rail order.
    pub const ALL: [Domain; 8] = [
        Domain::Home,
        Domain::Finances,
        Domain::Projects,
        Domain::Housing,
        Domain::Health,
        Domain::Music,
        Domain::Watchlist,
        Domain::Assets,
    ];

    /// The name shown in the rail tooltip and the sidebar header.
    pub fn title(self) -> &'static str {
        match self {
            Domain::Home => "Home",
            Domain::Finances => "Finances",
            Domain::Projects => "Projects",
            Domain::Housing => "Housing",
            Domain::Health => "Health & Fitness",
            Domain::Music => "Music",
            Domain::Watchlist => "Watchlist",
            Domain::Assets => "Assets",
        }
    }

    /// The Lucide icon name for the rail button and the sidebar header.
    pub fn icon(self) -> &'static str {
        match self {
            Domain::Home => "house",
            Domain::Finances => "wallet",
            Domain::Projects => "folder-kanban",
            Domain::Housing => "warehouse",
            Domain::Health => "activity",
            Domain::Music => "music",
            Domain::Watchlist => "film",
            Domain::Assets => "folder-open",
        }
    }

    /// The sidebar rows of the domain, in order.
    pub fn rows(self) -> &'static [Link] {
        match self {
            Domain::Home => tree::HOME,
            Domain::Finances => tree::FINANCES,
            Domain::Projects => tree::PROJECTS,
            Domain::Housing => tree::HOUSING,
            Domain::Health => tree::HEALTH,
            Domain::Music => tree::MUSIC,
            Domain::Watchlist => tree::WATCHLIST,
            Domain::Assets => tree::ASSETS,
        }
    }
}

/// The row whose route is `route`, with its domain. `route` must already be canonical (see [`parse`]).
fn row_for(route: &str) -> Option<(Domain, &'static Link)> {
    Domain::ALL.iter().find_map(|&domain| {
        domain
            .rows()
            .iter()
            .find(|row| row.route == route)
            .map(|row| (domain, row))
    })
}

/// The rail index (into [`Domain::ALL`]) of the domain that owns `route`. `None` for any route with no row.
pub fn domain_for_route(route: &str) -> Option<usize> {
    let route = parse(route)?;
    let (domain, _) = row_for(route)?;
    Domain::ALL.iter().position(|&d| d == domain)
}

/// The page title for `route`: its row's label. `/storage` keeps its own title, as the egui navbar showed it. Returns
/// "Not ported yet" for a route with no row.
pub fn title_for(route: &str) -> &'static str {
    let Some(route) = parse(route) else {
        return "Not ported yet";
    };
    if route == "/storage" {
        return "Assets & Storage";
    }
    row_for(route).map_or("Not ported yet", |(_, row)| row.label)
}

/// The breadcrumbs for `route`: its domain's title, then the page title (Area > Page). A route with no row has only
/// the "Not ported yet" crumb.
pub fn crumbs(route: &str) -> Vec<&'static str> {
    match parse(route).and_then(row_for) {
        Some((domain, _)) => vec![domain.title(), title_for(route)],
        None => vec![title_for(route)],
    }
}

/// The route for `path` when the app has a row for it, with a trailing slash dropped (except on `/`). `None` for any
/// other path.
pub fn parse(path: &str) -> Option<&'static str> {
    let path = if path.len() == 1 {
        path
    } else {
        path.trim_end_matches('/')
    };
    Domain::ALL
        .iter()
        .flat_map(|domain| domain.rows().iter())
        .find(|row| row.route == path)
        .map(|row| row.route)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn domains_are_in_rail_order() {
        let titles: Vec<_> = Domain::ALL.iter().map(|d| d.title()).collect();
        assert_eq!(
            titles,
            [
                "Home",
                "Finances",
                "Projects",
                "Housing",
                "Health & Fitness",
                "Music",
                "Watchlist",
                "Assets"
            ]
        );
    }

    #[test]
    fn routes_are_unique() {
        let mut seen = HashSet::new();
        for domain in Domain::ALL {
            for row in domain.rows() {
                assert!(seen.insert(row.route), "{} appears twice", row.route);
            }
        }
    }

    #[test]
    fn every_domain_and_row_names_an_icon() {
        for domain in Domain::ALL {
            assert!(!domain.icon().is_empty(), "{} has no icon", domain.title());
            assert!(!domain.rows().is_empty(), "{} has no rows", domain.title());
            for row in domain.rows() {
                assert!(!row.icon.is_empty(), "{} has no icon", row.route);
            }
        }
    }

    #[test]
    fn finances_rows_match_the_spec() {
        let labels: Vec<_> = Domain::Finances.rows().iter().map(|r| r.label).collect();
        assert_eq!(
            labels,
            [
                "Overview",
                "Transactions",
                "Accounts",
                "Incomes",
                "Bills",
                "Budgets",
                "Debts & Loans",
                "Wishlist"
            ]
        );
        assert_eq!(Domain::Finances.rows()[1].route, "/finances/transactions");
        assert_eq!(Domain::Home.rows()[0].route, "/");
        assert_eq!(Domain::Assets.rows()[0].route, "/storage");
    }

    #[test]
    fn domain_for_route_is_the_rail_index() {
        assert_eq!(domain_for_route("/"), Some(0));
        assert_eq!(domain_for_route("/finances/bills"), Some(1));
        assert_eq!(domain_for_route("/projects"), Some(2));
        assert_eq!(domain_for_route("/housing/pets"), Some(3));
        assert_eq!(domain_for_route("/health/fasting"), Some(4));
        assert_eq!(domain_for_route("/music/dj"), Some(5));
        assert_eq!(domain_for_route("/watchlist/books"), Some(6));
        assert_eq!(domain_for_route("/storage"), Some(7));
        assert_eq!(domain_for_route("/todos/"), Some(0));
        assert_eq!(domain_for_route("/finances/nope"), None);
        assert_eq!(domain_for_route("/nope"), None);
    }

    #[test]
    fn title_follows_the_row() {
        assert_eq!(title_for("/finances/transactions"), "Transactions");
        assert_eq!(title_for("/finances"), "Overview");
        assert_eq!(title_for("/todos"), "Todos");
        assert_eq!(title_for("/notebooks"), "Notebooks");
        assert_eq!(title_for("/inbox"), "Inbox");
        assert_eq!(title_for("/storage"), "Assets & Storage");
        assert_eq!(title_for("/watchlist"), "All Media");
        assert_eq!(title_for("/nope"), "Not ported yet");
    }

    #[test]
    fn crumbs_are_area_then_page() {
        assert_eq!(crumbs("/finances/bills"), ["Finances", "Bills"]);
        assert_eq!(crumbs("/"), ["Home", "Overview"]);
        assert_eq!(crumbs("/nope"), ["Not ported yet"]);
    }

    #[test]
    fn parse_ignores_a_trailing_slash_and_rejects_unknown_routes() {
        assert_eq!(parse("/todos/"), Some("/todos"));
        assert_eq!(parse("/"), Some("/"));
        assert_eq!(parse("/finances/bills"), Some("/finances/bills"));
        assert_eq!(parse("/storage"), Some("/storage"));
        assert_eq!(parse("/finances/nope"), None);
        assert_eq!(parse("/nope"), None);
    }

    #[test]
    fn every_route_of_the_egui_client_is_in_the_tree() {
        // The routes dispatched in crates/app/src/lib.rs and tests/routes.rs, plus the Focus page.
        for route in [
            "/",
            "/todos",
            "/habits",
            "/notes",
            "/inbox",
            "/notebooks",
            "/focus",
            "/watchlist",
            "/watchlist/movies",
            "/watchlist/series",
            "/watchlist/books",
            "/music",
            "/music/piano",
            "/music/guitar",
            "/music/dj",
            "/health",
            "/health/fasting",
            "/health/workouts",
            "/health/measurements",
            "/housing",
            "/housing/pets",
            "/housing/groceries",
            "/housing/wishlist",
            "/finances",
            "/finances/transactions",
            "/finances/accounts",
            "/finances/incomes",
            "/finances/bills",
            "/finances/budgets",
            "/finances/debts",
            "/finances/wishlist",
            "/projects",
            "/storage",
        ] {
            assert_eq!(parse(route), Some(route), "missing {route}");
        }
    }
}
