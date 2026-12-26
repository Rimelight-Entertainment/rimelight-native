//! Media's pages: the page table of `pages.rs`, and the typed address of each row.

use rimelight_shell::routes::Page;

mod pages;

pub use pages::SITE;

/// The window's pages. The open files, the voice recorder and the camera have tabs. Home and Files are the two buttons left
/// of the tabs: a pane shows them in place of a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Home,
    Files,
    Voice,
    Camera,
    /// An open picture or canvas, by its slot.
    Image(usize),
    /// An open song or video, by its slot.
    Player(usize),
    /// An open text file, by its slot.
    Text(usize),
}

impl Route {
    /// The page of a tab's route.
    pub fn from_route(route: &str) -> Route {
        Self::parse(route).unwrap_or(Self::Home)
    }

    /// The name the panes go by (MediaPane.kind).
    pub fn kind(self) -> &'static str {
        match self {
            Route::Home => "home",
            Route::Files => "files",
            Route::Voice => "voice",
            Route::Camera => "camera",
            Route::Image(_) => "image",
            Route::Player(_) => "player",
            Route::Text(_) => "text",
        }
    }

    pub fn slot(self) -> Option<usize> {
        match self {
            Route::Image(slot) | Route::Player(slot) | Route::Text(slot) => Some(slot),
            _ => None,
        }
    }

    /// Its row in the page table.
    pub fn entry(self) -> Option<&'static Page> {
        SITE.find(&self.path())
    }

    /// Home and Files have no tab in the strip.
    pub fn has_tab(self) -> bool {
        !matches!(self, Route::Home | Route::Files)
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
