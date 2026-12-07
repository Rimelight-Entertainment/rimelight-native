//! Scopes of content (decision 0049 answer 2): a page belongs to a project, a team, a department or the company. The scope
//! picker's rules and the access checks for a move are plain functions here.
//!
//! A project has two names. Its key is the `:key` of its `/p/:key/...` route (what URLs carry); its id is the UUID the content
//! API takes as a scope id. A route only knows the key, so it is resolved against the project list ([`resolve_project`]);
//! a page from the server carries the id, which maps back to the key for its route ([`Scope::from_page`]).

use space_client::content::{PageScope, ScopeKind};
use space_page_kit::projects::Project;

/// Where a page lives. Company pages have no id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Company,
    /// `key` is the route segment (`/p/:key`); `id` is the scope id the API takes. A scope parsed from a route has an empty
    /// `id` until [`resolve_project`] fills it.
    Project {
        key: String,
        id: String,
    },
    Team(String),
    Department(String),
}

impl Scope {
    /// The client's scope value for list and create calls.
    pub fn to_page_scope(&self) -> PageScope {
        match self {
            Scope::Company => PageScope {
                kind: ScopeKind::Company,
                id: None,
            },
            Scope::Project { id, .. } => PageScope {
                kind: ScopeKind::Project,
                id: Some(id.clone()),
            },
            Scope::Team(id) => PageScope {
                kind: ScopeKind::Team,
                id: Some(id.clone()),
            },
            Scope::Department(id) => PageScope {
                kind: ScopeKind::Department,
                id: Some(id.clone()),
            },
        }
    }

    /// The scope a page's scope fields name (`scope_kind`, `scope_id`), with the project list to find a project's key. A
    /// non-company kind without an id is Company. A project the list does not have keeps its id as its key (the list is
    /// not loaded yet); such a route does not open that project.
    pub fn from_page(kind: ScopeKind, id: Option<&str>, projects: &[Project]) -> Scope {
        match (kind, id) {
            (ScopeKind::Project, Some(id)) => Scope::Project {
                key: project_key_of_id(id, projects),
                id: id.to_string(),
            },
            (ScopeKind::Team, Some(id)) => Scope::Team(id.to_string()),
            (ScopeKind::Department, Some(id)) => Scope::Department(id.to_string()),
            _ => Scope::Company,
        }
    }

    /// The id inside the scope (`None` for Company).
    pub fn id(&self) -> Option<&str> {
        match self {
            Scope::Company => None,
            Scope::Project { id, .. } => Some(id),
            Scope::Team(id) | Scope::Department(id) => Some(id),
        }
    }
}

/// The key of the project with `id`, or the id itself when the list has no such project.
fn project_key_of_id(id: &str, projects: &[Project]) -> String {
    projects
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.key.clone())
        .unwrap_or_else(|| id.to_string())
}

/// Resolves a project scope from a route against the project list: the key finds the project, and its id is filled in.
/// A key the list does not have stays unresolved (empty id). Other scopes are returned unchanged.
pub fn resolve_project(scope: Scope, projects: &[Project]) -> Scope {
    match scope {
        Scope::Project { key, .. } => match projects.iter().find(|p| p.key == key) {
            Some(project) => Scope::Project {
                key,
                id: project.id.clone(),
            },
            None => Scope::Project {
                key,
                id: String::new(),
            },
        },
        other => other,
    }
}

/// What a route's scope does before its page loads: open it, wait for the project list, or refuse it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeReady {
    Open(Scope),
    Wait,
    NotFound,
    /// The project list failed to load before it could resolve the key; the message is the request's error.
    Failed(String),
}

/// Resolves a route's scope for opening. A project key is looked up in the list. While the list has not loaded, the route
/// waits, or fails when the list request failed (`load_error`); once it has loaded, an unknown key is not found. The server is
/// never asked with an empty project id.
pub fn ready_scope(
    scope: Scope,
    list_loaded: bool,
    load_error: Option<&str>,
    projects: &[Project],
) -> ScopeReady {
    let resolved = resolve_project(scope, projects);
    match &resolved {
        Scope::Project { id, .. } if id.is_empty() => {
            if list_loaded {
                ScopeReady::NotFound
            } else if let Some(message) = load_error {
                ScopeReady::Failed(message.to_string())
            } else {
                ScopeReady::Wait
            }
        }
        _ => ScopeReady::Open(resolved),
    }
}

/// The caller's access on a scope, as `PageSummary.my_access` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    None,
    View,
    Edit,
    Manage,
}

/// Parses `my_access`. Unknown text is no access.
pub fn parse_access(text: &str) -> Access {
    match text {
        "manage" => Access::Manage,
        "edit" => Access::Edit,
        "view" => Access::View,
        _ => Access::None,
    }
}

/// Edit or better (new pages, drafts, the editor).
pub fn can_edit(access: Access) -> bool {
    matches!(access, Access::Edit | Access::Manage)
}

/// Manage (visibility, delete, invite, move out of the scope).
pub fn can_manage(access: Access) -> bool {
    access == Access::Manage
}

/// A move needs manage on the page's current scope and on the scope it goes to (CMS.4 default: PATCH .../scope).
pub fn can_move(from: Access, to: Access) -> bool {
    can_manage(from) && can_manage(to)
}

/// One row of the scope picker: the scope and its label ("Company", "Project: Atlas", ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeChoice {
    pub scope: Scope,
    pub label: String,
}

/// The picker's choices in order: Company first, then the projects, the teams and the departments the caller can see. Teams
/// and departments are `(id, name)`; projects come from the project list (each keeps its key for its route).
pub fn scope_choices(
    projects: &[Project],
    teams: &[(String, String)],
    departments: &[(String, String)],
) -> Vec<ScopeChoice> {
    let mut out = vec![ScopeChoice {
        scope: Scope::Company,
        label: "Company".to_string(),
    }];
    for project in projects {
        out.push(ScopeChoice {
            scope: Scope::Project {
                key: project.key.clone(),
                id: project.id.clone(),
            },
            label: format!("Project: {}", project.name),
        });
    }
    for (id, name) in teams {
        out.push(ScopeChoice {
            scope: Scope::Team(id.clone()),
            label: format!("Team: {name}"),
        });
    }
    for (id, name) in departments {
        out.push(ScopeChoice {
            scope: Scope::Department(id.clone()),
            label: format!("Department: {name}"),
        });
    }
    out
}

/// The picker's choices without the page's current scope (a move to the same scope is refused before the request).
pub fn move_targets(current: &Scope, choices: &[ScopeChoice]) -> Vec<ScopeChoice> {
    choices
        .iter()
        .filter(|c| &c.scope != current)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn project(key: &str, id: &str, name: &str) -> Project {
        Project {
            id: id.into(),
            key: key.into(),
            name: name.into(),
        }
    }

    #[test]
    fn company_is_first_then_projects_teams_departments() {
        let choices = scope_choices(
            &[project("ATL", "p1-uuid", "Atlas")],
            &pairs(&[("t1", "Art")]),
            &pairs(&[("d1", "Ops")]),
        );
        let labels: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Company", "Project: Atlas", "Team: Art", "Department: Ops"]
        );
    }

    #[test]
    fn project_choices_keep_both_key_and_id() {
        let choices = scope_choices(&[project("ATL", "p1-uuid", "Atlas")], &[], &[]);
        assert_eq!(
            choices[1].scope,
            Scope::Project {
                key: "ATL".into(),
                id: "p1-uuid".into()
            }
        );
    }

    #[test]
    fn teams_and_departments_keep_their_ids_and_order() {
        let choices = scope_choices(
            &[],
            &pairs(&[("t2", "Design"), ("t1", "Art")]),
            &pairs(&[("d9", "Ops")]),
        );
        assert_eq!(choices[0].scope, Scope::Company);
        assert_eq!(choices[1].scope, Scope::Team("t2".into()));
        assert_eq!(choices[1].label, "Team: Design");
        assert_eq!(choices[2].scope, Scope::Team("t1".into()));
        assert_eq!(choices[3].scope, Scope::Department("d9".into()));
        assert_eq!(choices[3].label, "Department: Ops");
        assert_eq!(choices.len(), 4);
    }

    #[test]
    fn move_targets_drop_the_current_scope() {
        let choices = scope_choices(&[project("ATL", "p1-uuid", "Atlas")], &[], &[]);
        let current = Scope::Project {
            key: "ATL".into(),
            id: "p1-uuid".into(),
        };
        let targets = move_targets(&current, &choices);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].scope, Scope::Company);
    }

    #[test]
    fn move_needs_manage_on_both_scopes() {
        assert!(can_move(Access::Manage, Access::Manage));
        assert!(!can_move(Access::Manage, Access::Edit));
        assert!(!can_move(Access::Edit, Access::Manage));
        assert!(!can_move(Access::View, Access::View));
    }

    #[test]
    fn access_text_parses() {
        assert_eq!(parse_access("edit"), Access::Edit);
        assert_eq!(parse_access("manage"), Access::Manage);
        assert_eq!(parse_access("weird"), Access::None);
        assert!(can_edit(Access::Edit) && !can_edit(Access::View));
    }

    #[test]
    fn page_scope_round_trips() {
        let s = Scope::Team("t9".into());
        let p = s.to_page_scope();
        assert_eq!(Scope::from_page(p.kind, p.id.as_deref(), &[]), s);
        assert_eq!(
            Scope::from_page(ScopeKind::Company, None, &[]),
            Scope::Company
        );
        assert_eq!(Scope::Company.id(), None);
    }

    #[test]
    fn a_project_page_scope_maps_its_id_to_the_key() {
        let list = [project("ATL", "p1-uuid", "Atlas")];
        let scope = Scope::from_page(ScopeKind::Project, Some("p1-uuid"), &list);
        assert_eq!(
            scope,
            Scope::Project {
                key: "ATL".into(),
                id: "p1-uuid".into()
            }
        );
        assert_eq!(scope.id(), Some("p1-uuid"));
        assert_eq!(scope.to_page_scope().id.as_deref(), Some("p1-uuid"));
    }

    #[test]
    fn a_route_waits_for_the_list_then_opens_or_is_not_found() {
        let list = [project("ATL", "p1-uuid", "Atlas")];
        let key = |k: &str| Scope::Project {
            key: k.into(),
            id: String::new(),
        };
        assert_eq!(ready_scope(key("ATL"), false, None, &[]), ScopeReady::Wait);
        assert_eq!(
            ready_scope(key("ATL"), true, None, &[]),
            ScopeReady::NotFound
        );
        assert_eq!(
            ready_scope(key("ATL"), true, None, &list),
            ScopeReady::Open(Scope::Project {
                key: "ATL".into(),
                id: "p1-uuid".into()
            })
        );
        assert_eq!(
            ready_scope(key("NOPE"), true, None, &list),
            ScopeReady::NotFound
        );
        assert_eq!(
            ready_scope(Scope::Company, false, None, &[]),
            ScopeReady::Open(Scope::Company),
            "company needs no list"
        );
    }

    #[test]
    fn a_route_fails_when_the_list_request_failed() {
        let list = [project("ATL", "p1-uuid", "Atlas")];
        let key = |k: &str| Scope::Project {
            key: k.into(),
            id: String::new(),
        };
        assert_eq!(
            ready_scope(key("ATL"), false, Some("Server unavailable"), &[]),
            ScopeReady::Failed("Server unavailable".into())
        );
        assert_eq!(
            ready_scope(key("ATL"), false, Some("Server unavailable"), &list),
            ScopeReady::Open(Scope::Project {
                key: "ATL".into(),
                id: "p1-uuid".into()
            }),
            "a key the list has still opens"
        );
        assert_eq!(
            ready_scope(key("ATL"), true, Some("Server unavailable"), &[]),
            ScopeReady::NotFound,
            "a loaded list is not failed"
        );
        assert_eq!(
            ready_scope(Scope::Company, false, Some("Server unavailable"), &[]),
            ScopeReady::Open(Scope::Company)
        );
    }

    #[test]
    fn a_route_key_resolves_to_the_project_id() {
        let list = [project("ATL", "p1-uuid", "Atlas")];
        let parsed = Scope::Project {
            key: "ATL".into(),
            id: String::new(),
        };
        let resolved = resolve_project(parsed, &list);
        assert_eq!(resolved.id(), Some("p1-uuid"));
        assert_eq!(
            resolved.to_page_scope().id.as_deref(),
            Some("p1-uuid"),
            "the API gets the UUID, never the key"
        );
        let unknown = resolve_project(
            Scope::Project {
                key: "NOPE".into(),
                id: String::new(),
            },
            &list,
        );
        assert_eq!(unknown.id(), Some(""), "an unknown key stays unresolved");
        assert_eq!(
            resolve_project(Scope::Team("t1".into()), &list),
            Scope::Team("t1".into())
        );
    }
}
