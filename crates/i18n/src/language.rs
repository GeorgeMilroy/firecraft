//! The languages compiled into the program and the current language.
//!
//! The current language is one process-wide atomic index into [`languages`]. `tr!` is called from
//! deep inside interface code, every frame; passing a language handle down to every call would
//! add a parameter to nearly every function of the `ui` crate for a value the user changes
//! perhaps once. An atomic needs no lock, works the same on the web (one thread) and the desktop,
//! and makes a change visible to the next frame, so a change takes effect at once without a
//! restart (UX-347, UX-061). `Relaxed` ordering is enough: the index publishes no other data, and
//! the tables it selects are immutable statics.
//!
//! [`with_language`] overrides the current language for the calling thread only, for the length
//! of a closure. Tests use it, so that tests running in parallel threads never see each other's
//! language (QA-060), and so may a caller that must produce text in a fixed language.

use core::cell::Cell;
use core::fmt;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::catalog::Catalog;

/// A language the program can show its interface in.
#[derive(Clone, Copy)]
pub struct Language {
    pub(crate) catalog: &'static Catalog,
}

impl Language {
    /// English, the language of the keys. It needs no catalog, and every other language falls
    /// back to it.
    pub const ENGLISH: Self = Self {
        catalog: &crate::compiled::ENGLISH,
    };

    /// The BCP 47 tag, such as `en` or `pt-BR`.
    #[must_use]
    pub fn tag(self) -> &'static str {
        self.catalog.tag
    }

    /// The language's name in that language, as the language chooser shows it.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.catalog.name
    }

    /// Whether every message is translated. Messages an incomplete catalog lacks show in
    /// English.
    #[must_use]
    pub fn is_complete(self) -> bool {
        self.catalog.complete
    }

    /// Whether a fluent speaker has reviewed the catalog. The language chooser labels a catalog
    /// that no one has reviewed as machine-translated (UX-347).
    #[must_use]
    pub fn is_reviewed(self) -> bool {
        self.catalog.reviewed
    }

    /// Whether this is an artificial language for testing, such as the accented and lengthened
    /// `en-XA`. The language chooser should not offer it to users.
    #[must_use]
    pub fn is_pseudo(self) -> bool {
        self.catalog.pseudo
    }
}

impl PartialEq for Language {
    fn eq(&self, other: &Self) -> bool {
        self.catalog.tag == other.catalog.tag
    }
}

impl Eq for Language {}

impl fmt::Debug for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Language({})", self.catalog.tag)
    }
}

/// Every language compiled into the program: English first, then the others by tag.
#[must_use]
pub fn languages() -> &'static [Language] {
    crate::compiled::LANGUAGES
}

/// The language with exactly this tag, ignoring ASCII case.
#[must_use]
pub fn language(tag: &str) -> Option<Language> {
    languages()
        .iter()
        .copied()
        .find(|language| language.tag().eq_ignore_ascii_case(tag))
}

/// The best available language for a requested tag, such as the operating system's or the
/// browser's language: the exact tag, then a language with the same base language (preferring
/// one whose tag is just the base language), then English. A pseudo-language is chosen only by
/// its exact tag.
///
/// `_` is accepted as a separator, since operating systems report tags such as `fr_CA`.
///
/// ```
/// use firecraft_i18n::{Language, resolve};
///
/// assert_eq!(resolve("en-GB"), Language::ENGLISH);
/// assert_eq!(resolve("xx"), Language::ENGLISH);
/// assert_eq!(resolve("en_xa").tag(), "en-XA");
/// ```
#[must_use]
pub fn resolve(requested: &str) -> Language {
    let normalized = requested.trim().replace('_', "-");
    if let Some(found) = language(&normalized) {
        return found;
    }
    let base = base_language(&normalized);
    let candidates = || {
        languages()
            .iter()
            .copied()
            .filter(|language| !language.is_pseudo())
            .filter(|language| base_language(language.tag()).eq_ignore_ascii_case(base))
    };
    candidates()
        .find(|language| language.tag().eq_ignore_ascii_case(base))
        .or_else(|| candidates().next())
        .unwrap_or(Language::ENGLISH)
}

fn base_language(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);

std::thread_local! {
    static OVERRIDE: Cell<Option<Language>> = const { Cell::new(None) };
}

/// Makes `language` the current language of the whole program. Text produced from now on is in
/// that language; the interface shows it from its next frame, so it should request a repaint.
pub fn set_language(language: Language) {
    // Every `Language` a caller can hold is in the table, so the search always succeeds.
    if let Some(index) = languages()
        .iter()
        .position(|candidate| *candidate == language)
    {
        CURRENT.store(index, Ordering::Relaxed);
    }
}

/// The language `tr!` translates into on this thread.
#[must_use]
pub fn current_language() -> Language {
    OVERRIDE.with(Cell::get).unwrap_or_else(|| {
        languages()
            .get(CURRENT.load(Ordering::Relaxed))
            .copied()
            .unwrap_or(Language::ENGLISH)
    })
}

/// Runs `f` with `language` as the current language of this thread only, then restores the
/// previous one, also if `f` panics.
///
/// ```
/// use firecraft_i18n::{Language, current_language, resolve, with_language};
///
/// let pseudo = resolve("en-XA");
/// with_language(pseudo, || assert_eq!(current_language(), pseudo));
/// assert_eq!(current_language(), Language::ENGLISH);
/// ```
pub fn with_language<R>(language: Language, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Language>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0;
            OVERRIDE.with(|cell| cell.set(previous));
        }
    }
    let _restore = Restore(OVERRIDE.with(|cell| cell.replace(Some(language))));
    f()
}

#[cfg(test)]
mod tests {
    use super::{Language, current_language, language, languages, resolve, with_language};
    use super::{OVERRIDE, set_language};
    use core::cell::Cell;
    use firecraft_testkit::covers;

    #[test]
    fn english_comes_first_and_the_pseudo_language_is_marked() {
        covers!("UX-347");
        let all = languages();
        assert_eq!(all.first(), Some(&Language::ENGLISH));
        assert_eq!(Language::ENGLISH.name(), "English");
        assert!(Language::ENGLISH.is_complete());
        assert!(!Language::ENGLISH.is_pseudo());
        let pseudo = language("en-XA").expect("the pseudo-language is compiled in");
        assert!(pseudo.is_pseudo());
        assert!(pseudo.is_complete());
        assert!(!pseudo.is_reviewed());
        assert_eq!(format!("{pseudo:?}"), "Language(en-XA)");
        let mut tags: Vec<&str> = all.iter().skip(1).map(|language| language.tag()).collect();
        let sorted = {
            let mut sorted = tags.clone();
            sorted.sort_unstable();
            sorted
        };
        assert_eq!(tags, sorted);
        tags.dedup();
        assert_eq!(Some(tags.len()), all.len().checked_sub(1));
    }

    #[test]
    fn a_requested_tag_resolves_to_the_best_available_language() {
        covers!("UX-347");
        let pseudo = language("en-XA").expect("compiled in");
        for (requested, expected) in [
            ("en", Language::ENGLISH),
            ("EN-us", Language::ENGLISH),
            ("en-XA", pseudo),
            ("en_xa", pseudo),
            (" en-XA ", pseudo),
            ("en-XB", Language::ENGLISH),
            ("de-CH", Language::ENGLISH),
            ("", Language::ENGLISH),
            ("-", Language::ENGLISH),
        ] {
            assert_eq!(resolve(requested), expected, "{requested:?}");
        }
    }

    #[test]
    fn a_thread_override_is_scoped_and_restored_after_a_panic() {
        covers!("UX-347", "QA-060");
        let pseudo = language("en-XA").expect("compiled in");
        // The outer override keeps this test independent of the process-wide language.
        with_language(Language::ENGLISH, || {
            with_language(pseudo, || {
                assert_eq!(current_language(), pseudo);
                with_language(Language::ENGLISH, || {
                    assert_eq!(current_language(), Language::ENGLISH);
                });
                assert_eq!(current_language(), pseudo);
                // Another thread does not see this thread's override.
                let elsewhere = std::thread::spawn(|| OVERRIDE.with(Cell::get))
                    .join()
                    .expect("the thread ends");
                assert_eq!(elsewhere, None);
            });
            let unwound = std::panic::catch_unwind(|| {
                with_language(pseudo, || panic!("a failing caller"));
            });
            assert!(unwound.is_err());
            assert_eq!(current_language(), Language::ENGLISH);
        });
    }

    /// The only test that changes the process-wide language. Every other test that depends on
    /// the language sets it with `with_language`, which takes precedence, so this test cannot
    /// disturb them even when they share a process.
    #[test]
    fn setting_the_language_takes_effect_at_once() {
        covers!("UX-347", "UX-061");
        let pseudo = language("en-XA").expect("compiled in");
        set_language(pseudo);
        assert_eq!(current_language(), pseudo);
        assert_eq!(crate::tr!("Open"), "[Öpéñ ··]");
        set_language(Language::ENGLISH);
        assert_eq!(current_language(), Language::ENGLISH);
        assert_eq!(crate::tr!("Open"), "Open");
    }
}
