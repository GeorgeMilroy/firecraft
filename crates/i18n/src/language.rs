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

    /// Whether this is the generated pseudo-language `en-XA` (feature `pseudo`): accented,
    /// bracketed and lengthened English, for tests. The language chooser should not offer it to
    /// users.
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
/// browser's language. The first rule that finds a language wins:
///
/// 1. the language whose tag is the requested one, ignoring ASCII case (`_` is accepted as a
///    separator, since operating systems report tags such as `fr_CA`);
/// 2. the requested tag with subtags removed from the end one at a time, down to two subtags
///    (`zh-Hant-TW` finds `zh-Hant`);
/// 3. for a Chinese tag without a script, the script its region implies: `TW`, `HK` and `MO`
///    give Traditional (`zh-Hant`), `CN`, `SG`, `MY` and no region give Simplified (`zh-Hans`);
/// 4. the bare base language (`es-MX` finds `es`);
/// 5. the only language with the same base language, or, among several, the one its catalog
///    marks `default = true` (`pt` finds `pt-BR` when that is marked);
/// 6. English.
///
/// A pseudo-language is chosen only by rule 1.
///
/// ```
/// use firecraft_i18n::{Language, resolve};
///
/// assert_eq!(resolve("en-GB"), Language::ENGLISH);
/// assert_eq!(resolve("en_us"), Language::ENGLISH);
/// assert_eq!(resolve("xx"), Language::ENGLISH);
/// ```
#[must_use]
pub fn resolve(requested: &str) -> Language {
    resolve_in(languages(), requested)
}

/// [`resolve`] over `available` rather than the compiled languages, so that tests can try the
/// rules with stand-in catalogs.
pub(crate) fn resolve_in(available: &[Language], requested: &str) -> Language {
    // The requested tag is compared subtag by subtag rather than rebuilt as text, which keeps
    // this code, compiled into the browser module, small.
    let subtags: Vec<&str> = requested.trim().split(['-', '_']).collect();
    let find = |wanted: &[&str], pseudo_too: bool| {
        available
            .iter()
            .copied()
            .filter(|language| pseudo_too || !language.is_pseudo())
            .find(|language| has_subtags(language.tag(), wanted))
    };
    if let Some(found) = find(&subtags, true) {
        return found;
    }
    let base = subtags.first().copied().unwrap_or_default();
    if base.is_empty() {
        return Language::ENGLISH;
    }
    for length in (2..subtags.len()).rev() {
        if let Some(found) = subtags
            .get(..length)
            .and_then(|shorter| find(shorter, false))
        {
            return found;
        }
    }
    if let Some(script) = chinese_script(&subtags)
        && let Some(found) = find(&[base, script], false)
    {
        return found;
    }
    if let Some(found) = find(&[base], false) {
        return found;
    }
    let same_base = |language: &Language| {
        !language.is_pseudo() && base_language(language.tag()).eq_ignore_ascii_case(base)
    };
    let mut candidates = available.iter().copied().filter(same_base);
    match (candidates.next(), candidates.next()) {
        (Some(only), None) => only,
        (Some(_), Some(_)) => available
            .iter()
            .copied()
            .filter(same_base)
            .find(|language| language.catalog.default_for_language)
            .unwrap_or(Language::ENGLISH),
        (None, _) => Language::ENGLISH,
    }
}

/// Whether `tag` consists of exactly the subtags `wanted`, ignoring ASCII case.
fn has_subtags(tag: &str, wanted: &[&str]) -> bool {
    let mut own = tag.split('-');
    wanted.iter().all(|subtag| {
        own.next()
            .is_some_and(|mine| mine.eq_ignore_ascii_case(subtag))
    }) && own.next().is_none()
}

/// The script of a Chinese tag that names none, implied by its region; `None` for a tag that is
/// not Chinese, already names a script, or has a region this small table does not know. Chinese
/// is the one UX-347 language written in two scripts whose tags often name only a region, so a
/// table of six regions stands in for the full CLDR likely-subtags data.
fn chinese_script(subtags: &[&str]) -> Option<&'static str> {
    let (language, rest) = subtags.split_first()?;
    if !language.eq_ignore_ascii_case("zh") {
        return None;
    }
    let second = rest.first().copied().unwrap_or_default();
    let is_script = second.len() == 4 && second.chars().all(|c| c.is_ascii_alphabetic());
    if is_script {
        return None;
    }
    let is_region = (second.len() == 2 && second.chars().all(|c| c.is_ascii_alphabetic()))
        || (second.len() == 3 && second.chars().all(|c| c.is_ascii_digit()));
    if !is_region {
        return Some("Hans");
    }
    let region = |name: &str| second.eq_ignore_ascii_case(name);
    if region("TW") || region("HK") || region("MO") {
        Some("Hant")
    } else if region("CN") || region("SG") || region("MY") {
        Some("Hans")
    } else {
        None
    }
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
    // `try_with`, because `tr!` may run inside another thread-local value's destructor, after
    // this thread's override is gone; the process-wide language is the right answer then.
    OVERRIDE
        .try_with(Cell::get)
        .ok()
        .flatten()
        .unwrap_or_else(|| {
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
/// use firecraft_i18n::{Language, current_language, languages, with_language};
///
/// let last = *languages().last().unwrap_or(&Language::ENGLISH);
/// with_language(last, || assert_eq!(current_language(), last));
/// ```
pub fn with_language<R>(language: Language, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Language>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0;
            // Fails only while the thread is being torn down, when nothing reads it any more.
            let _ = OVERRIDE.try_with(|cell| cell.set(previous));
        }
    }
    // During thread teardown the override cannot be set; `f` then sees the process-wide
    // language, as `current_language` does.
    let Ok(previous) = OVERRIDE.try_with(|cell| cell.replace(Some(language))) else {
        return f();
    };
    let _restore = Restore(previous);
    f()
}

#[cfg(test)]
mod tests {
    use super::{Language, current_language, language, languages, resolve, resolve_in};
    use super::{OVERRIDE, set_language, with_language};
    use crate::catalog::Catalog;
    use core::cell::Cell;
    use firecraft_testkit::covers;

    fn pseudo() -> Language {
        language("en-XA").expect("the `pseudo` feature is on in tests")
    }

    #[test]
    fn english_comes_first_and_the_pseudo_language_last() {
        covers!("UX-347");
        let all = languages();
        assert_eq!(all.first(), Some(&Language::ENGLISH));
        assert_eq!(Language::ENGLISH.name(), "English");
        assert!(Language::ENGLISH.is_complete());
        assert!(!Language::ENGLISH.is_pseudo());
        let pseudo = pseudo();
        assert_eq!(all.last(), Some(&pseudo));
        assert!(pseudo.is_pseudo());
        assert!(pseudo.is_complete());
        assert!(!pseudo.is_reviewed());
        assert_eq!(format!("{pseudo:?}"), "Language(en-XA)");
        // The real languages, between the two, are sorted by tag and listed once.
        let real: Vec<&Language> = all
            .iter()
            .skip(1)
            .take_while(|language| !language.is_pseudo())
            .collect();
        let mut tags: Vec<&str> = real.iter().map(|language| language.tag()).collect();
        let sorted = {
            let mut sorted = tags.clone();
            sorted.sort_unstable();
            sorted
        };
        assert_eq!(tags, sorted);
        tags.dedup();
        assert_eq!(Some(tags.len()), all.len().checked_sub(2));
    }

    #[test]
    fn a_requested_tag_resolves_to_the_best_available_language() {
        covers!("UX-347");
        let pseudo = pseudo();
        for (requested, expected) in [
            ("en", Language::ENGLISH),
            ("EN-us", Language::ENGLISH),
            ("en-XA", pseudo),
            ("en_xa", pseudo),
            (" en-XA ", pseudo),
            // A pseudo-language is found only by its exact tag.
            ("en-XA-u-nu-latn", Language::ENGLISH),
            ("en-XB", Language::ENGLISH),
            ("de-CH", Language::ENGLISH),
            ("", Language::ENGLISH),
            ("-", Language::ENGLISH),
        ] {
            assert_eq!(resolve(requested), expected, "{requested:?}");
        }
    }

    const fn stand_in(tag: &'static str, default_for_language: bool) -> Catalog {
        Catalog {
            tag,
            name: tag,
            complete: false,
            reviewed: false,
            pseudo: false,
            default_for_language,
            entries: &[],
        }
    }

    static ZH_HANS: Catalog = stand_in("zh-Hans", false);
    static ZH_HANT: Catalog = stand_in("zh-Hant", false);
    static PT_BR: Catalog = stand_in("pt-BR", true);
    static PT_PT: Catalog = stand_in("pt-PT", false);
    static ES: Catalog = stand_in("es", false);
    static ES_419: Catalog = stand_in("es-419", false);
    static FR_CA: Catalog = stand_in("fr-CA", false);
    static DE_AT: Catalog = stand_in("de-AT", false);
    static DE_CH: Catalog = stand_in("de-CH", false);

    #[test]
    fn regional_and_script_tags_find_the_catalog_their_users_read() {
        covers!("UX-347");
        let [hans, hant, pt_br, pt_pt, es, es_419, fr_ca, de_at, de_ch] = [
            &ZH_HANS, &ZH_HANT, &PT_BR, &PT_PT, &ES, &ES_419, &FR_CA, &DE_AT, &DE_CH,
        ]
        .map(|catalog| Language { catalog });
        let available = [
            Language::ENGLISH,
            de_at,
            de_ch,
            es,
            es_419,
            fr_ca,
            pt_br,
            pt_pt,
            hans,
            hant,
        ];
        for (requested, expected) in [
            // Rule 3: the region implies the script.
            ("zh-TW", hant),
            ("zh-HK", hant),
            ("zh-MO", hant),
            ("zh_TW", hant),
            ("ZH-tw", hant),
            ("zh", hans),
            ("zh-CN", hans),
            ("zh-SG", hans),
            ("zh-MY", hans),
            // Rule 2: a named script wins over the region.
            ("zh-Hant-TW", hant),
            ("zh-Hans-TW", hans),
            ("zh-Hant-CN", hant),
            ("zh-Hant", hant),
            // Rule 3 knows no other region; rule 5 finds two Chinese catalogs, neither marked
            // the default, so English.
            ("zh-US", Language::ENGLISH),
            // Rule 1, then rule 5: `pt-BR` is marked the default for Portuguese.
            ("pt-PT", pt_pt),
            ("pt", pt_br),
            ("pt-AO", pt_br),
            // Rule 4: Mexico has no catalog of its own, and the bare `es` comes before the
            // regional `es-419`, since the rules do not know which regions 419 contains.
            ("es-MX", es),
            ("es-419", es_419),
            ("es_419", es_419),
            // Rule 5: the only French catalog.
            ("fr", fr_ca),
            ("fr-FR", fr_ca),
            // Rule 5: two German catalogs and no default.
            ("de", Language::ENGLISH),
            ("de-DE", Language::ENGLISH),
            ("de-CH-1996", de_ch),
            ("xx", Language::ENGLISH),
        ] {
            assert_eq!(resolve_in(&available, requested), expected, "{requested:?}");
        }
    }

    #[test]
    fn a_thread_override_is_scoped_and_restored_after_a_panic() {
        covers!("UX-347", "QA-060");
        let pseudo = pseudo();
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

    /// `tr!` inside the destructor of another thread-local value, while the thread ends, gives
    /// text instead of a panic.
    #[test]
    fn text_can_be_made_while_a_thread_ends() {
        covers!("UX-347");
        struct Late(std::sync::mpsc::Sender<String>);
        impl Drop for Late {
            fn drop(&mut self) {
                let text = with_language(Language::ENGLISH, || crate::tr!("Open"));
                let _ = self.0.send(text);
            }
        }
        std::thread_local! {
            static LATE: Cell<Option<Late>> = const { Cell::new(None) };
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Touch the override first, so that it is set up before `LATE` and torn down in any
            // order the platform chooses relative to it.
            with_language(Language::ENGLISH, || {});
            LATE.with(|late| late.set(Some(Late(sender))));
        })
        .join()
        .expect("the thread ends without a panic");
        assert_eq!(receiver.recv().as_deref(), Ok("Open"));
    }

    /// The only test that changes the process-wide language. Every other test that depends on
    /// the language sets it with `with_language`, which takes precedence, so this test cannot
    /// disturb them even when they share a process.
    #[test]
    fn setting_the_language_takes_effect_at_once() {
        covers!("UX-347");
        let pseudo = pseudo();
        set_language(pseudo);
        assert_eq!(current_language(), pseudo);
        assert_eq!(crate::tr!("Open"), "[Öþéñ ·]");
        set_language(Language::ENGLISH);
        assert_eq!(current_language(), Language::ENGLISH);
        assert_eq!(crate::tr!("Open"), "Open");
    }
}
