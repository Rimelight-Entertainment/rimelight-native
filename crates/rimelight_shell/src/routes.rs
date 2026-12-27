//! An app's pages, and what the shared shell models need to know about them.
//!
//! An app declares its pages once, as a [`SiteMap`]: the rail areas, and one [`Page`] for every address. The rail, the side
//! bar, the highlighted row and the trail of pages above a page are all read from it. What one app alone needs of a page goes
//! in the page's `extra` column. [`pages!`](crate::pages) declares a table and a typed address for each of its rows at once.
//!
//! An app implements [`Routes`] on a zero-sized type
//! and names it as the type parameter of the models ([`crate::tabs::PageTabs`], [`crate::tiles::TileLayout`],
//! [`crate::workspace::Workspaces`]). The trait has no `self`, so the models stay plain data with no runtime cost.
pub trait Routes: Clone + Default + std::fmt::Debug + 'static {
    /// A rail area. Saved by its id (see [`Routes::area_id`]).
    type Area: Copy + Eq + std::fmt::Debug;
    /// The route new tabs, empty groups and new workspaces open on.
    const HOME_ROUTE: &'static str;
    /// The rail area a new workspace starts in.
    const HOME_AREA: Self::Area;
    /// The page title of `route`, or `None` when `route` is not a known page (the tab keeps its title then).
    fn title(route: &str) -> Option<String>;
    /// The saved id of `area`.
    fn area_id(area: Self::Area) -> &'static str;
    /// The area saved as `id`, or `None` for an unknown id.
    fn area_from_id(id: &str) -> Option<Self::Area>;
}

/// The copied link of `route` in an app with no web address: `scheme` (such as `rimelight-personal://`) and the route
/// without its leading slash.
pub fn link_for(scheme: &str, route: &str) -> String {
    format!("{scheme}{}", route.trim_matches('/'))
}

/// The route such a link opens. `None` when `link` is not one of `scheme`.
pub fn route_from_link(scheme: &str, link: &str) -> Option<String> {
    let rest = link.strip_prefix(scheme)?;
    Some(format!("/{}", rest.trim_matches('/')))
}

/// A place on the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    /// Its saved id.
    pub id: &'static str,
    pub title: &'static str,
    /// A Lucide icon name, in kebab case.
    pub icon: &'static str,
}

/// One page of an app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page<X: 'static = ()> {
    /// Its address. A `:name` segment stands for any one segment, as in `/canvas/:id`, and a last `*name` for all the rest.
    pub path: &'static str,
    pub title: &'static str,
    /// A Lucide icon name, in kebab case.
    pub icon: &'static str,
    /// The id of the rail area it is under. `None` for a page that belongs to none, such as Settings.
    pub area: Option<&'static str>,
    /// The side bar heading it is listed under.
    pub section: Option<&'static str>,
    /// The `path` of the page above it, when that is more than its area.
    pub parent: Option<&'static str>,
    /// The app's own columns.
    pub extra: X,
}

impl Page {
    /// A page that is in no area.
    pub const fn new(path: &'static str, title: &'static str, icon: &'static str) -> Self {
        Self::with(path, title, icon, ())
    }
}

impl<X: Copy> Page<X> {
    /// A page in no area, with the app's own columns.
    pub const fn with(
        path: &'static str,
        title: &'static str,
        icon: &'static str,
        extra: X,
    ) -> Self {
        Self {
            path,
            title,
            icon,
            area: None,
            section: None,
            parent: None,
            extra,
        }
    }

    pub const fn in_area(mut self, area: &'static str) -> Self {
        self.area = Some(area);
        self
    }

    pub const fn in_section(mut self, section: &'static str) -> Self {
        self.section = Some(section);
        self
    }

    pub const fn under(mut self, parent: &'static str) -> Self {
        self.parent = Some(parent);
        self
    }

    /// True when the address has a `:name` or `*name` segment. Such a page has no side bar row.
    pub fn has_params(&self) -> bool {
        self.path
            .split('/')
            .any(|segment| segment.starts_with([':', '*']))
    }
}

/// The values of the `:name` and `*name` segments of `pattern` in `path`, in order, or `None` when `path` is not an address
/// of it.
pub fn match_path<'a>(pattern: &str, path: &'a str) -> Option<Vec<&'a str>> {
    let mut values = Vec::new();
    let mut rest = Some(path);
    for wanted in pattern.split('/') {
        let now = rest?;
        if wanted.starts_with('*') {
            if now.is_empty() {
                return None;
            }
            values.push(now);
            rest = None;
            continue;
        }
        let (segment, after) = match now.split_once('/') {
            Some((segment, after)) => (segment, Some(after)),
            None => (now, None),
        };
        if wanted.starts_with(':') {
            if segment.is_empty() {
                return None;
            }
            values.push(segment);
        } else if wanted != segment {
            return None;
        }
        rest = after;
    }
    rest.is_none().then_some(values)
}

/// `pattern` with its `:name` and `*name` segments filled by `values`, in order.
pub fn fill(pattern: &str, values: &[&dyn std::fmt::Display]) -> String {
    let mut values = values.iter();
    let segments: Vec<String> = pattern
        .split('/')
        .map(|segment| match segment.starts_with([':', '*']) {
            true => values
                .next()
                .map_or_else(|| segment.to_owned(), ToString::to_string),
            false => segment.to_owned(),
        })
        .collect();
    segments.join("/")
}

/// An address without its trailing slash.
pub fn trimmed(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" if path.starts_with('/') => "/",
        trimmed => trimmed,
    }
}

/// One line of an area's side bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarLine<X: 'static = ()> {
    Heading(&'static str),
    Page(&'static Page<X>),
}

/// An app's pages. The areas are in rail order, and an area's pages are in side bar order.
#[derive(Debug, Clone, Copy)]
pub struct SiteMap<X: 'static = ()> {
    pub areas: &'static [Area],
    pub pages: &'static [Page<X>],
}

impl<X: Copy + PartialEq> SiteMap<X> {
    /// The page at `path`. A trailing slash is ignored. An address without parameters wins over one with them.
    pub fn find(&self, path: &str) -> Option<&'static Page<X>> {
        let path = trimmed(path);
        self.pages
            .iter()
            .find(|page| page.path == path)
            .or_else(|| {
                self.pages
                    .iter()
                    .find(|page| match_path(page.path, path).is_some())
            })
    }

    /// The rail index of the area with this id.
    pub fn area_index(&self, id: &str) -> Option<usize> {
        self.areas.iter().position(|area| area.id == id)
    }

    /// The pages with a side bar row in `area`. The first is the one the rail button opens.
    pub fn rows<'a>(&self, area: &'a str) -> impl Iterator<Item = &'static Page<X>> + use<'a, X> {
        self.pages
            .iter()
            .filter(move |page| page.area == Some(area) && !page.has_params())
    }

    /// The side bar of `area`: its rows, with a heading where the section changes.
    pub fn sidebar(&self, area: &str) -> Vec<SidebarLine<X>> {
        let mut lines = Vec::new();
        let mut section = None;
        for page in self.rows(area) {
            if page.section != section {
                section = page.section;
                lines.extend(section.map(SidebarLine::Heading));
            }
            lines.push(SidebarLine::Page(page));
        }
        lines
    }

    /// The page at `path` and the pages above it, the top one first. Empty for an unknown address.
    pub fn trail(&self, path: &str) -> Vec<&'static Page<X>> {
        let mut trail = Vec::new();
        let mut next = self.find(path);
        while let Some(page) = next {
            // A table whose parents form a loop must not hang the window.
            if trail.contains(&page) {
                break;
            }
            trail.push(page);
            next = page
                .parent
                .and_then(|parent| self.pages.iter().find(|page| page.path == parent));
        }
        trail.reverse();
        trail
    }

    /// The line of `area`'s side bar to highlight for `path`: the page's own row, or the row of the nearest page above it.
    pub fn selected_line(&self, area: &str, path: &str) -> Option<usize> {
        let lines = self.sidebar(area);
        self.trail(path).iter().rev().find_map(|&page| {
            lines
                .iter()
                .position(|line| *line == SidebarLine::Page(page))
        })
    }

    /// What is wrong with the table, for an app's test. Empty when nothing is.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (index, page) in self.pages.iter().enumerate() {
            let path = page.path;
            if self
                .pages
                .iter()
                .skip(index + 1)
                .any(|other| other.path == path)
            {
                problems.push(format!(
                    "Two pages use the address {path}. Each address can be used only once."
                ));
            }
            if page
                .area
                .is_some_and(|area| self.area_index(area).is_none())
            {
                problems.push(format!(
                    "The page {} ({path}) belongs to a rail button that does not exist.",
                    page.title
                ));
            }
            if page
                .parent
                .is_some_and(|parent| !self.pages.iter().any(|other| other.path == parent))
            {
                problems.push(format!(
                    "The page {} ({path}) sits under a page that does not exist.",
                    page.title
                ));
            }
        }
        for area in self.areas {
            // Pages that need a parameter count: the app opens such an area on a chosen item.
            if !self.pages.iter().any(|page| page.area == Some(area.id)) {
                problems.push(format!(
                    "The {} rail button has no pages, so it would open nothing.",
                    area.title
                ));
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE: SiteMap = SiteMap {
        areas: &[Area {
            id: "home",
            title: "Home",
            icon: "house",
        }],
        pages: &[
            Page::new("/", "Dashboard", "layout-dashboard").in_area("home"),
            Page::new("/canvas", "Canvas", "presentation")
                .in_area("home")
                .in_section("Work"),
            Page::new("/canvas/:id", "Canvas", "presentation")
                .in_area("home")
                .under("/canvas"),
            Page::new("/settings", "Settings", "settings"),
        ],
    };

    #[test]
    fn finds_a_page_by_its_address() {
        assert_eq!(SITE.find("/").map(|page| page.title), Some("Dashboard"));
        assert_eq!(SITE.find("/canvas/").map(|page| page.path), Some("/canvas"));
        assert_eq!(
            SITE.find("/canvas/7").map(|page| page.path),
            Some("/canvas/:id")
        );
        assert_eq!(SITE.find("/canvas/7/8"), None);
        assert_eq!(SITE.find(""), None);
        assert_eq!(SITE.find("/nope"), None);
    }

    #[test]
    fn the_side_bar_has_headings_and_no_parameter_pages() {
        let lines = SITE.sidebar("home");
        assert_eq!(lines.len(), 3);
        assert_eq!(lines.get(1), Some(&SidebarLine::Heading("Work")));
    }

    #[test]
    fn a_page_below_a_row_highlights_that_row() {
        assert_eq!(SITE.selected_line("home", "/canvas/7"), Some(2));
        assert_eq!(SITE.selected_line("home", "/settings"), None);
        let trail: Vec<_> = SITE
            .trail("/canvas/7")
            .iter()
            .map(|page| page.path)
            .collect();
        assert_eq!(trail, ["/canvas", "/canvas/:id"]);
    }

    #[test]
    fn a_sound_table_has_no_problems() {
        assert_eq!(SITE.problems(), Vec::<String>::new());
    }
}

impl Area {
    pub const fn new(id: &'static str, title: &'static str, icon: &'static str) -> Self {
        Self { id, title, icon }
    }
}

/// Declares an app's page table. Every app writes it in its `<app>_nav/src/pages.rs`.
///
/// With `for Route`, an enum the app declares, the table also says how that typed address reads and writes its paths, so
/// the pages are listed once. A row is then a [`Page`] and, after `=>`, the variant it is, when it has one, written as both
/// a pattern and a value; the names in `[..]` are its `:name` and `*name` segments, each read with `FromStr`.
///
/// ```ignore
/// rimelight_shell::pages! {
///     pub const SITE: SiteMap<()> for Route, areas: AREAS;
///     Page::new("/", "Home", "house") => Home,
///     Page::new("/notes/:version", "Version", "scroll-text") => Notes(Area::Home, version) [version],
/// }
/// ```
///
/// It gives `SITE`, `Route::parse(path)` and `Route::path()`.
#[macro_export]
macro_rules! pages {
    (
        $(#[$doc:meta])*
        pub const $site:ident: SiteMap<$extra:ty>, areas: $areas:expr;
        $($page:expr),+ $(,)?
    ) => {
        $(#[$doc])*
        pub const $site: $crate::routes::SiteMap<$extra> = $crate::routes::SiteMap {
            areas: $areas,
            pages: &[$($page),+],
        };
    };
    (
        $(#[$doc:meta])*
        pub const $site:ident: SiteMap<$extra:ty> for $route:ident, areas: $areas:expr;
        $(
            $page:expr
            $(=> $variant:ident $(($($args:tt)*))? $([$($param:ident),+])?)?
        ),+ $(,)?
    ) => {
        $(#[$doc])*
        pub const $site: $crate::routes::SiteMap<$extra> = $crate::routes::SiteMap {
            areas: $areas,
            pages: &[$($page),+],
        };

        impl $route {
            /// The page at `path`, a trailing slash ignored.
            pub fn parse(path: &str) -> Option<Self> {
                let path = $crate::routes::trimmed(path);
                $($(
                    if let Some(values) = $crate::routes::match_path($page.path, path) {
                        let mut values = values.into_iter();
                        $($(let $param = values.next()?.parse().ok()?;)+)?
                        let _ = values.next();
                        return Some(Self::$variant $(($($args)*))?);
                    }
                )?)+
                None
            }

            /// Its address.
            pub fn path(&self) -> String {
                match self {
                    $($(
                        Self::$variant $(($($args)*))? => {
                            $crate::routes::fill($page.path, &[$($(&$param),+)?])
                        }
                    )?)+
                    #[allow(unreachable_patterns)]
                    _ => "/".to_owned(),
                }
            }
        }
    };
}

/// Routes and areas for the shell models' tests. The route titles are the ones the Space manifest gives these routes,
/// and a route that is not listed here is not a known page.
#[cfg(test)]
pub(crate) mod test_routes {
    use super::Routes;

    /// The two rail areas the model tests use.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum TestArea {
        Home,
        Projects,
    }

    /// The test routes: Home is `/home`.
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
    pub struct TestRoutes;

    impl Routes for TestRoutes {
        type Area = TestArea;
        const HOME_ROUTE: &'static str = "/home";
        const HOME_AREA: TestArea = TestArea::Home;

        fn title(route: &str) -> Option<String> {
            let title = match route {
                "/home" => "Dashboard",
                "/home/todos" => "Tasks",
                "/home/notes" => "Notes",
                "/home/time" => "Timesheet",
                _ => return None,
            };
            Some(title.to_owned())
        }

        fn area_id(area: TestArea) -> &'static str {
            match area {
                TestArea::Home => "home",
                TestArea::Projects => "projects",
            }
        }

        fn area_from_id(id: &str) -> Option<TestArea> {
            [TestArea::Home, TestArea::Projects]
                .into_iter()
                .find(|&area| Self::area_id(area) == id)
        }
    }
}
