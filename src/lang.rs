//! Languages of the game the program can read. Its own windows are Russian in
//! any case: only what comes from the game changes.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    Ru,
    En,
}

impl Lang {
    /// By the first line of a copied item.
    pub fn of(item: &str) -> Option<Self> {
        let t = item.trim_start_matches('\u{feff}').trim_start();
        if t.starts_with("Класс предмета:") {
            Some(Self::Ru)
        } else if t.starts_with("Item Class:") {
            Some(Self::En)
        } else {
            None
        }
    }

    /// The trade site has names in the language of its address and takes only
    /// those in a search.
    pub fn host(self) -> &'static str {
        match self {
            Self::Ru => "ru.pathofexile.com",
            Self::En => "www.pathofexile.com",
        }
    }

    /// Name of a file with words in this language.
    pub fn file(self, name: &str) -> String {
        match self {
            Self::Ru => format!("{name}.json"),
            Self::En => format!("{name}-en.json"),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Ru => "русский",
            Self::En => "английский",
        }
    }
}
