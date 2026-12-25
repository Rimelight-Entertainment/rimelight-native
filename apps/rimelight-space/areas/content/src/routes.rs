//! Routes of the content area (CMS.6). The scope homes and their page routes, plus the admin and review pages.
//!
//! - `/p/:key/{wiki,blog,docs,legal}`, `/company/{wiki,blog,docs,legal}` (the scope home of a collection)
//! - `/company/teams/:id/wiki`, `/company/departments/:id/wiki` (a team or department has only the wiki)
//! - the same with `/:page` (one page; `?mode=edit` opens it in edit mode)
//! - `/admin/content/page-types`, `/home/reviews`, `/p/:key/content` (game content), `/p/:key/content/pages/:page` (its pages)

use crate::scope::Scope;
use uuid::Uuid;

/// The page types admin page.
pub const PAGE_TYPES_ROUTE: &str = "/admin/content/page-types";
/// The reviews page (every pending version the caller can review).
pub const REVIEWS_ROUTE: &str = "/home/reviews";

/// A content collection of a scope. A scope home lists one; its pages belong to one. A team or department has only the wiki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collection {
    Wiki,
    Blog,
    Docs,
    Legal,
}

impl Collection {
    /// The route segment of the collection.
    pub fn slug(self) -> &'static str {
        match self {
            Collection::Wiki => "wiki",
            Collection::Blog => "blog",
            Collection::Docs => "docs",
            Collection::Legal => "legal",
        }
    }

    /// The collection a route segment names, or `None` for any other segment.
    pub fn from_slug(slug: &str) -> Option<Collection> {
        match slug {
            "wiki" => Some(Collection::Wiki),
            "blog" => Some(Collection::Blog),
            "docs" => Some(Collection::Docs),
            "legal" => Some(Collection::Legal),
            _ => None,
        }
    }
}

/// A parsed content route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    ScopeHome(Scope, Collection),
    Page {
        scope: Scope,
        collection: Collection,
        page: String,
        edit: bool,
    },
    PageTypes,
    Reviews,
    /// Game content of the project with this key: the versioned items, currencies and so on.
    Game(String),
    /// The text of a page of game content.
    GamePage {
        key: String,
        page: Uuid,
    },
    /// The releases of game content.
    GameReleases,
    /// What players suggest about the wiki.
    GameSuggestions,
    /// What players share from Rimelight Companion.
    GameShared,
}

/// The scope home's route. A team or department scope always has the wiki, so its route is the wiki's whatever
/// `collection` is given.
pub fn home_route(scope: &Scope, collection: Collection) -> String {
    let slug = collection.slug();
    match scope {
        Scope::Company => format!("/company/{slug}"),
        Scope::Project { key, .. } => format!("/p/{key}/{slug}"),
        Scope::Team(id) => format!("/company/teams/{id}/{}", Collection::Wiki.slug()),
        Scope::Department(id) => format!("/company/departments/{id}/{}", Collection::Wiki.slug()),
    }
}

/// One page's route. `edit` adds `?mode=edit`.
pub fn page_route(scope: &Scope, collection: Collection, page: &str, edit: bool) -> String {
    let base = format!("{}/{page}", home_route(scope, collection));
    if edit {
        format!("{base}?mode=edit")
    } else {
        base
    }
}

/// The list of a project's game content.
pub fn game_route(key: &str) -> String {
    format!("/p/{key}/content")
}

/// The text of one page of game content.
pub fn game_page_route(key: &str, page: Uuid) -> String {
    format!("{}/pages/{page}", game_route(key))
}

impl Collection {
    /// The collection's name as the UI shows it ("Wiki", "Blog", "Docs", "Legal").
    pub fn label(self) -> &'static str {
        match self {
            Collection::Wiki => "Wiki",
            Collection::Blog => "Blog",
            Collection::Docs => "Docs",
            Collection::Legal => "Legal",
        }
    }
}

/// The full public address of a page: the API base the client uses, then the page's route. A trailing slash on the base is
/// dropped, so the address never has `//` at the join.
pub fn public_address(api_base: &str, route: &str) -> String {
    format!("{}{route}", api_base.trim_end_matches('/'))
}

/// Parses a path (a query string is allowed on pages). `None` for anything else, including empty segments.
pub fn parse(path: &str) -> Option<Route> {
    let (path, query) = match path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path, ""),
    };
    let edit = query.split('&').any(|kv| kv == "mode=edit");
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return None;
    }
    let wiki = Collection::Wiki;
    let (scope, collection, rest) = match segments.as_slice() {
        ["admin", "content", "page-types"] => return Some(Route::PageTypes),
        ["home", "reviews"] => return Some(Route::Reviews),
        ["p", key, "content"] => return Some(Route::Game(key.to_string())),
        ["p", _, "content", "releases"] => return Some(Route::GameReleases),
        ["p", _, "content", "suggestions"] => return Some(Route::GameSuggestions),
        ["p", _, "content", "shared"] => return Some(Route::GameShared),
        ["p", key, "content", "pages", page] => {
            return Some(Route::GamePage {
                key: key.to_string(),
                page: Uuid::parse_str(page).ok()?,
            });
        }
        ["company", "teams", id, slug, rest @ ..] if *slug == wiki.slug() => {
            (Scope::Team(id.to_string()), wiki, rest)
        }
        ["company", "departments", id, slug, rest @ ..] if *slug == wiki.slug() => {
            (Scope::Department(id.to_string()), wiki, rest)
        }
        ["company", slug, rest @ ..] => (Scope::Company, Collection::from_slug(slug)?, rest),
        ["p", key, slug, rest @ ..] => (
            // The route names the key; the id is filled in by `scope::resolve_project` against the project list.
            Scope::Project {
                key: key.to_string(),
                id: String::new(),
            },
            Collection::from_slug(slug)?,
            rest,
        ),
        _ => return None,
    };
    match rest {
        [] => Some(Route::ScopeHome(scope, collection)),
        [page] => Some(Route::Page {
            scope,
            collection,
            page: page.to_string(),
            edit,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_address_joins_the_base_and_the_route() {
        let route = "/company/wiki/handbook";
        assert_eq!(
            public_address("https://api.example.test", route),
            "https://api.example.test/company/wiki/handbook"
        );
        assert_eq!(
            public_address("https://api.example.test/", route),
            "https://api.example.test/company/wiki/handbook"
        );
    }

    fn project_key(key: &str) -> Scope {
        Scope::Project {
            key: key.into(),
            id: String::new(),
        }
    }

    #[test]
    fn project_routes_keep_the_key_and_leave_the_id_to_resolve() {
        let scope = parse("/p/ATL/wiki/pg1").map(|route| match route {
            Route::Page { scope, .. } => scope,
            other => panic!("not a page: {other:?}"),
        });
        assert_eq!(scope, Some(project_key("ATL")));
        assert_eq!(
            home_route(
                &Scope::Project {
                    key: "ATL".into(),
                    id: "p1-uuid".into()
                },
                Collection::Docs
            ),
            "/p/ATL/docs",
            "a resolved project still builds its route from the key"
        );
    }

    #[test]
    fn scope_homes_parse_with_their_collection() {
        assert_eq!(
            parse("/p/ATL/docs"),
            Some(Route::ScopeHome(project_key("ATL"), Collection::Docs))
        );
        assert_eq!(
            parse("/p/ATL/legal"),
            Some(Route::ScopeHome(project_key("ATL"), Collection::Legal))
        );
        assert_eq!(
            parse("/company/blog"),
            Some(Route::ScopeHome(Scope::Company, Collection::Blog))
        );
        assert_eq!(
            parse("/company/teams/t1/wiki"),
            Some(Route::ScopeHome(Scope::Team("t1".into()), Collection::Wiki))
        );
        assert_eq!(
            parse("/company/departments/d2/wiki"),
            Some(Route::ScopeHome(
                Scope::Department("d2".into()),
                Collection::Wiki
            ))
        );
    }

    #[test]
    fn pages_parse_with_their_collection_and_edit_mode() {
        assert_eq!(
            parse("/company/wiki/pg1"),
            Some(Route::Page {
                scope: Scope::Company,
                collection: Collection::Wiki,
                page: "pg1".into(),
                edit: false
            })
        );
        assert_eq!(
            parse("/p/ATL/blog/pg2?mode=edit"),
            Some(Route::Page {
                scope: project_key("ATL"),
                collection: Collection::Blog,
                page: "pg2".into(),
                edit: true
            })
        );
        assert_eq!(
            parse("/company/teams/t1/wiki/pg3"),
            Some(Route::Page {
                scope: Scope::Team("t1".into()),
                collection: Collection::Wiki,
                page: "pg3".into(),
                edit: false
            })
        );
    }

    #[test]
    fn admin_and_review_routes_parse() {
        assert_eq!(parse(PAGE_TYPES_ROUTE), Some(Route::PageTypes));
        assert_eq!(parse(&game_route("GAME")), Some(Route::Game("GAME".into())));
        let (key, page) = ("GAME".to_string(), Uuid::from_u128(7));
        let route = game_page_route(&key, page);
        assert_eq!(parse(&route), Some(Route::GamePage { key, page }));
        assert_eq!(parse("/p/GAME/content/pages/seven"), None);
        assert_eq!(parse("/p/GAME/content/releases"), Some(Route::GameReleases));
        assert_eq!(
            parse("/p/GAME/content/suggestions"),
            Some(Route::GameSuggestions)
        );
        assert_eq!(parse("/p/GAME/content/shared"), Some(Route::GameShared));
        assert_eq!(parse(REVIEWS_ROUTE), Some(Route::Reviews));
    }

    #[test]
    fn bad_paths_are_refused() {
        assert_eq!(parse("/p//docs"), None);
        assert_eq!(parse("/p/ATL/docs/a/b"), None);
        assert_eq!(parse("/p/ATL/news"), None);
        assert_eq!(parse("/company/knowledge"), None);
        assert_eq!(parse("/company/teams/t1"), None);
        assert_eq!(parse("/company/teams/t1/blog"), None);
        assert_eq!(parse("/company/departments/d1/legal/x"), None);
        assert_eq!(parse("/admin/content/collections"), None);
        assert_eq!(parse("/"), None);
    }

    #[test]
    fn builders_round_trip_through_parse() {
        for scope in [
            Scope::Company,
            project_key("ATL"),
            Scope::Team("t1".into()),
            Scope::Department("d1".into()),
        ] {
            let collections: &[Collection] = match scope {
                Scope::Team(_) | Scope::Department(_) => &[Collection::Wiki],
                _ => &[
                    Collection::Wiki,
                    Collection::Blog,
                    Collection::Docs,
                    Collection::Legal,
                ],
            };
            for &collection in collections {
                assert_eq!(
                    parse(&home_route(&scope, collection)),
                    Some(Route::ScopeHome(scope.clone(), collection))
                );
                assert_eq!(
                    parse(&page_route(&scope, collection, "x1", true)),
                    Some(Route::Page {
                        scope: scope.clone(),
                        collection,
                        page: "x1".into(),
                        edit: true
                    })
                );
            }
        }
    }
}
