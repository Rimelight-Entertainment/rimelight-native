//! What Rimelight Companion knows, without its window: the game's content (`pack`), the patch notes (`notes`), the player's
//! decks, guides and hero builds (`decks`, `guides`, `hero_builds`), what players share on the website (`online`), what is new there (`news`), the addresses of the app's pages (`nav`), and the copy kept on this
//! computer with the player's settings (`store`).

pub mod decks;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
pub mod guides;
pub mod hero_builds;
pub mod news;
pub mod notes;
pub mod online;
pub mod pack;
pub mod store;

/// The languages of the app. The game's content has its own list, and a text that isn't in the player's language is English.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Portuguese,
}

impl Language {
    /// `pt` and `pt-BR` are Portuguese, everything else is English.
    pub fn from_code(code: &str) -> Self {
        match code.starts_with("pt") {
            true => Self::Portuguese,
            false => Self::English,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Portuguese => "pt",
        }
    }

    /// The one of the two texts that is in this language.
    pub fn pick<'a>(self, english: &'a str, portuguese: &'a str) -> &'a str {
        match self {
            Self::English => english,
            Self::Portuguese => portuguese,
        }
    }
}
