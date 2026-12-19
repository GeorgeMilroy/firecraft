//! The compiled form of a catalog. The build script writes these tables from the TOML files in
//! `catalogs/`; nothing here parses anything.

use crate::plural::Category;

/// The translations of one language.
#[derive(Debug)]
pub(crate) struct Catalog {
    /// The BCP 47 tag, from the file name.
    pub tag: &'static str,
    /// The language's name in that language, for the language chooser.
    pub name: &'static str,
    /// Whether every key must be translated (the checker then reports a missing key).
    pub complete: bool,
    /// Whether a fluent speaker has reviewed the catalog (UX-347 labels it otherwise).
    pub reviewed: bool,
    /// Whether this is the generated pseudo-language, whose text is made from the English text
    /// when it is looked up, so that it has no entries.
    pub pseudo: bool,
    /// Whether `resolve` picks this catalog for its base language when the requested tag matches
    /// no catalog more closely and several share the base language (`default = true`).
    pub default_for_language: bool,
    /// Sorted by context, then key, byte-wise, for binary search.
    pub entries: &'static [Entry],
}

#[derive(Debug)]
pub(crate) struct Entry {
    /// Empty when the message has no context.
    pub context: &'static str,
    /// The English text; for a plural message, its English `other` form.
    pub key: &'static str,
    pub message: Message,
}

// Only the generated tables construct these, and no catalog ships until the languages of UX-347
// arrive; the crate's tests construct them from the test catalogs.
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "constructed only by catalog tables, none of which ships yet"
    )
)]
#[derive(Debug)]
pub(crate) enum Message {
    Text(&'static str),
    Plural(Forms),
}

/// A plural message's forms by CLDR category.
#[derive(Debug)]
pub(crate) struct Forms {
    pub zero: Option<&'static str>,
    pub one: Option<&'static str>,
    pub two: Option<&'static str>,
    pub few: Option<&'static str>,
    pub many: Option<&'static str>,
    pub other: &'static str,
}

impl Forms {
    pub fn get(&self, category: Category) -> Option<&'static str> {
        match category {
            Category::Zero => self.zero,
            Category::One => self.one,
            Category::Two => self.two,
            Category::Few => self.few,
            Category::Many => self.many,
            Category::Other => Some(self.other),
        }
    }
}

impl Catalog {
    pub fn lookup(&self, context: &str, key: &str) -> Option<&'static Message> {
        let entries = self.entries;
        let index = entries
            .binary_search_by(|entry| (entry.context, entry.key).cmp(&(context, key)))
            .ok()?;
        entries.get(index).map(|entry| &entry.message)
    }
}
