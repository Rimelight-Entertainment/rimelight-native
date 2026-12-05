//! Navigation for the Rimelight Personal app: the left rail's domains and each domain's sidebar rows, as data.
//!
//! The rail lists [`Domain::ALL`] in order. The sidebar lists [`Domain::entries`] for the active domain: section headings
//! and route rows. Each row names the route it opens and its Lucide icon. The functions here decide what the shell shows: which rail domain a route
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

/// One sidebar entry: a section heading (drawn, not a route), a route row, or a route row nested under the row above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Heading(&'static str),
    Row(Link),
    Child(Link),
}

/// A left-rail domain. Its entries are the sidebar while it is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Domain {
    Home,
    Finances,
    Projects,
    Housing,
    Health,
    Music,
    Watchlist,
    Admin,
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
        Domain::Admin,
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
            Domain::Admin => "Admin",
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
            Domain::Admin => "shield",
        }
    }

    /// The sidebar entries of the domain, in order: section headings and route rows.
    pub fn entries(self) -> &'static [Entry] {
        match self {
            Domain::Home => tree::HOME,
            Domain::Finances => tree::FINANCES,
            Domain::Projects => tree::PROJECTS,
            Domain::Housing => tree::HOUSING,
            Domain::Health => tree::HEALTH,
            Domain::Music => tree::MUSIC,
            Domain::Watchlist => tree::WATCHLIST,
            Domain::Admin => tree::ADMIN,
        }
    }

    /// The route rows of the domain, in order. Section headings are left out.
    pub fn rows(self) -> impl Iterator<Item = &'static Link> {
        self.entries().iter().filter_map(|entry| match entry {
            Entry::Row(link) | Entry::Child(link) => Some(link),
            Entry::Heading(_) => None,
        })
    }

    /// The route of the domain's first row: the page its rail button and phone tab open.
    pub fn first_route(self) -> Option<&'static str> {
        self.rows().next().map(|link| link.route)
    }

    /// The route of the sidebar entry at `index`. `None` for a heading or an index past the end.
    pub fn route_at(self, index: usize) -> Option<&'static str> {
        match self.entries().get(index)? {
            Entry::Row(link) | Entry::Child(link) => Some(link.route),
            Entry::Heading(_) => None,
        }
    }

    /// The sidebar index of the row for `route`, counting headings. `None` when the domain has no row for it.
    pub fn sidebar_index(self, route: &str) -> Option<usize> {
        self.entries().iter().position(
            |entry| matches!(entry, Entry::Row(link) | Entry::Child(link) if link.route == route),
        )
    }
}

/// The row whose route is `route`, with its domain. `route` must already be canonical (see [`parse`]).
fn row_for(route: &str) -> Option<(Domain, &'static Link)> {
    Domain::ALL.iter().find_map(|&domain| {
        domain
            .rows()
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

/// The page title for `route`: its row's label. Returns "Not ported yet" for a route with no row.
pub fn title_for(route: &str) -> &'static str {
    let Some(route) = parse(route) else {
        return "Not ported yet";
    };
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
        .flat_map(|domain| domain.rows())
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
                "Admin",
            ]
        );
    }

    #[test]
    fn admin_lists_the_asset_tags_and_the_audit_log_in_sections() {
        let entries: Vec<_> = Domain::Admin
            .entries()
            .iter()
            .map(|entry| match entry {
                Entry::Heading(title) => *title,
                Entry::Row(link) | Entry::Child(link) => link.label,
            })
            .collect();
        assert_eq!(entries, ["Assets", "Asset tags", "Security", "Audit log"]);
        assert_eq!(Domain::Admin.first_route(), Some("/admin/asset-tags"));
        assert_eq!(Domain::Admin.route_at(1), Some("/admin/asset-tags"));
        assert_eq!(Domain::Admin.route_at(3), Some("/admin/audit"));
        assert_eq!(Domain::Admin.sidebar_index("/admin/audit"), Some(3));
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
            assert!(
                domain.rows().next().is_some(),
                "{} has no rows",
                domain.title()
            );
            for row in domain.rows() {
                assert!(!row.icon.is_empty(), "{} has no icon", row.route);
            }
        }
    }

    #[test]
    fn home_has_the_personal_and_lifestyle_sections() {
        let entries: Vec<_> = Domain::Home
            .entries()
            .iter()
            .map(|entry| match entry {
                Entry::Heading(title) => *title,
                Entry::Row(link) | Entry::Child(link) => link.label,
            })
            .collect();
        assert_eq!(
            entries,
            [
                "Personal",
                "Dashboard",
                "Mail",
                "Calendar",
                "Tasks",
                "Notebook",
                "Canvas",
                "Assets",
                "Lifestyle",
                "Habits"
            ]
        );
        assert_eq!(Domain::Home.route_at(0), None);
        assert_eq!(Domain::Home.route_at(1), Some("/"));
        assert_eq!(Domain::Home.route_at(7), Some("/assets"));
        assert_eq!(Domain::Home.route_at(8), None);
        assert_eq!(Domain::Home.route_at(9), Some("/habits"));
        assert_eq!(Domain::Home.route_at(10), None);
        assert_eq!(Domain::Home.sidebar_index("/assets"), Some(7));
        assert_eq!(Domain::Home.sidebar_index("/tasks"), Some(4));
        assert_eq!(Domain::Home.sidebar_index("/nope"), None);
    }

    #[test]
    fn finances_rows_match_the_spec() {
        let labels: Vec<_> = Domain::Finances.rows().map(|r| r.label).collect();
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
        assert_eq!(
            Domain::Finances.rows().nth(1).map(|row| row.route),
            Some("/finances/transactions")
        );
        assert_eq!(Domain::Home.first_route(), Some("/"));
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
        assert_eq!(domain_for_route("/admin/asset-tags"), Some(7));
        assert_eq!(domain_for_route("/admin/audit"), Some(7));
        assert_eq!(domain_for_route("/admin"), None);
        assert_eq!(domain_for_route("/assets"), Some(0));
        assert_eq!(domain_for_route("/tasks/"), Some(0));
        assert_eq!(domain_for_route("/notebook"), Some(0));
        assert_eq!(domain_for_route("/todos"), None);
        assert_eq!(domain_for_route("/focus"), None);
        assert_eq!(domain_for_route("/finances/nope"), None);
        assert_eq!(domain_for_route("/nope"), None);
    }

    #[test]
    fn title_follows_the_row() {
        assert_eq!(title_for("/finances/transactions"), "Transactions");
        assert_eq!(title_for("/finances"), "Overview");
        assert_eq!(title_for("/tasks"), "Tasks");
        assert_eq!(title_for("/notebook"), "Notebook");
        assert_eq!(title_for("/mail"), "Mail");
        assert_eq!(title_for("/"), "Dashboard");
        assert_eq!(title_for("/notes"), "Not ported yet");
        assert_eq!(title_for("/assets"), "Assets");
        assert_eq!(title_for("/watchlist"), "All Media");
        assert_eq!(title_for("/nope"), "Not ported yet");
        assert_eq!(title_for("/admin/asset-tags"), "Asset tags");
        assert_eq!(title_for("/admin/audit"), "Audit log");
    }

    #[test]
    fn crumbs_are_area_then_page() {
        assert_eq!(crumbs("/finances/bills"), ["Finances", "Bills"]);
        assert_eq!(crumbs("/admin/audit"), ["Admin", "Audit log"]);
        assert_eq!(crumbs("/"), ["Home", "Dashboard"]);
        assert_eq!(crumbs("/nope"), ["Not ported yet"]);
    }

    #[test]
    fn parse_ignores_a_trailing_slash_and_rejects_unknown_routes() {
        assert_eq!(parse("/tasks/"), Some("/tasks"));
        assert_eq!(parse("/todos"), None);
        assert_eq!(parse("/"), Some("/"));
        assert_eq!(parse("/finances/bills"), Some("/finances/bills"));
        assert_eq!(parse("/assets"), Some("/assets"));
        assert_eq!(parse("/admin/audit/"), Some("/admin/audit"));
        assert_eq!(parse("/admin/users"), None);
        assert_eq!(parse("/finances/nope"), None);
        assert_eq!(parse("/nope"), None);
    }

    #[test]
    fn every_route_of_the_egui_client_is_in_the_tree() {
        // The routes dispatched in crates/app/src/lib.rs and tests/routes.rs.
        for route in [
            "/",
            "/mail",
            "/calendar",
            "/tasks",
            "/notebook",
            "/canvas",
            "/habits",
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
            "/assets",
        ] {
            assert_eq!(parse(route), Some(route), "missing {route}");
        }
    }
}
