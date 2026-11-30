//! Space's routes for the shared shell models (`rimelight_shell`, ST2.5b): the rail areas, the Home route and the page
//! titles, all read from the `space_nav` manifest. The models are generic over [`rimelight_shell::Routes`], and
//! Space names [`SpaceRoutes`] as their type parameter (see the type aliases in `tiles.rs`, `workspace.rs` and `app_shell.rs`).

use std::cell::RefCell;
use std::collections::HashMap;

use canvas_ui::page::canvas_id_of;
use space_nav::Area;

thread_local! {
    /// The names of the canvases the canvas page has loaded or renamed, by canvas id (lower case). A canvas tab shows its name.
    static CANVAS_NAMES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Records the name of canvas `id` (the canvas page's `canvas-title-changed`). The key is the lower-case id `canvas_id_of` reads.
pub fn set_canvas_name(id: &str, name: &str) {
    CANVAS_NAMES.with(|names| {
        names
            .borrow_mut()
            .insert(id.to_lowercase(), name.to_owned());
    });
}

/// The name of canvas `id` once it is known.
fn canvas_name(id: &str) -> Option<String> {
    CANVAS_NAMES.with(|names| names.borrow().get(id).cloned())
}

/// The routes of the Space app: the `space_nav` manifest's pages and areas.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct SpaceRoutes;

impl rimelight_shell::Routes for SpaceRoutes {
    type Area = Area;
    const HOME_ROUTE: &'static str = super::history::HOME_ROUTE;
    const HOME_AREA: Area = Area::Home;

    fn title(route: &str) -> Option<String> {
        // A canvas route shows the canvas's name once the canvas page has announced it.
        if let Some(name) = canvas_id_of(route).and_then(|id| canvas_name(&id)) {
            return Some(name);
        }
        space_nav::parse(route).map(|matched| matched.page.title.to_owned())
    }

    fn area_id(area: Area) -> &'static str {
        match area {
            Area::Home => "home",
            Area::Chat => "chat",
            Area::Projects => "projects",
            Area::Company => "company",
            Area::People => "people",
            Area::Finance => "finance",
            Area::Customers => "customers",
            Area::Operations => "operations",
            Area::Analytics => "analytics",
            Area::Admin => "admin",
        }
    }

    fn area_from_id(id: &str) -> Option<Area> {
        Area::ALL
            .iter()
            .copied()
            .find(|&area| <Self as rimelight_shell::Routes>::area_id(area) == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rimelight_shell::Routes;

    #[test]
    fn every_area_round_trips_through_its_saved_id() {
        let mut ids = std::collections::HashSet::new();
        for area in Area::ALL {
            let id = SpaceRoutes::area_id(area);
            assert!(ids.insert(id), "{id} is used once");
            assert_eq!(SpaceRoutes::area_from_id(id), Some(area));
        }
        assert_eq!(SpaceRoutes::area_from_id("nowhere"), None);
    }

    #[test]
    fn home_route_has_the_manifest_title() {
        canvas_ui::set_route_scheme(canvas_ui::RouteScheme::Space);
        assert_eq!(
            SpaceRoutes::title(SpaceRoutes::HOME_ROUTE).as_deref(),
            space_nav::parse("/home").map(|matched| matched.page.title)
        );
        assert_eq!(SpaceRoutes::title("/no/such/page"), None);
    }
}
