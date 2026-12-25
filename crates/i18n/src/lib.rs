//! # firecraft-i18n (layer L0)
//!
//! The translation layer of ADR-0011: every user-facing string goes through [`tr!`] (PRD-018,
//! ARC-070). It has no internal dependencies; the `ui` crate and the CLI use it.
//!
//! ## Writing a message
//!
//! The English text is the key, written where it is shown. Variable parts are named
//! placeholders, never concatenation (ARC-071):
//!
//! ```
//! use firecraft_i18n::tr;
//!
//! let project = "shop-prod";
//! assert_eq!(tr!("Open"), "Open");
//! assert_eq!(tr!("Connected to {project}", project = project), "Connected to shop-prod");
//! ```
//!
//! A message that depends on a number gives its English `one` and `other` forms and the count.
//! The count selects the plural form of the current language from the CLDR rules, so French gets
//! its `many` form for a million and Polish its `few` and `many` forms. The `other` form is the
//! key that catalogs translate. `{count}` shows the number where it is written; either form may
//! leave it out, and the `one` form must otherwise use the same placeholders as the `other`
//! form:
//!
//! ```
//! use firecraft_i18n::tr;
//!
//! let selected = 3;
//! let folder = "archive";
//! assert_eq!(
//!     tr!(
//!         one: "Moved {count} document to {folder}",
//!         other: "Moved {count} documents to {folder}",
//!         count = selected,
//!         folder = folder,
//!     ),
//!     "Moved 3 documents to archive"
//! );
//! assert_eq!(
//!     tr!(one: "Delete this document", other: "Delete these {count} documents", count = 1),
//!     "Delete this document"
//! );
//! ```
//!
//! `count` accepts any primitive integer. It is shown with its `Display` implementation, without
//! digit grouping. Formatting numbers, dates and times for the user's settings belongs to the
//! formatting module of ARC-072 (a later stage); until then, a caller that wants a formatted
//! number formats it and passes the text as another placeholder.
//!
//! When one English text has two meanings that other languages may translate differently, a
//! context tells them apart. It comes first, and both call forms take it:
//!
//! ```
//! use firecraft_i18n::tr;
//!
//! let action = tr!("Open");
//! let state = tr!(context: "document state", "Open");
//! assert_eq!(action, state); // in English
//! ```
//!
//! `{{` and `}}` write a literal brace. A placeholder without an argument, an argument without a
//! placeholder, an argument given twice, a malformed placeholder, and an argument named `count`
//! outside the plural form are compile errors:
//!
//! ```compile_fail
//! use firecraft_i18n::tr;
//!
//! let name = "shop-prod";
//! let _ = tr!("Connected to {project}", name = name);
//! ```
//!
//! The error names the placeholder:
//!
//! ```text
//! error[E0080]: evaluation panicked: tr!: the placeholder {project} has no argument; add `project = ...`
//! ```
//!
//! ## Catalogs
//!
//! Each language other than English has one TOML file in `catalogs/`, named by its BCP 47 tag.
//! The build turns the files into sorted static tables, so nothing is read or parsed at run
//! time, on any platform:
//!
//! ```toml
//! [language]
//! name = "Français"   # the language's own name, for the language chooser
//! complete = false    # true: the catalog checker reports every missing message
//! reviewed = false    # false: the chooser labels the catalog machine-translated (UX-347)
//! default = false     # true: `resolve` picks it for its base language among several (`pt-BR`)
//!
//! [messages]
//! "Open" = "Ouvrir"
//! "Connected to {project}" = "Connecté à {project}"
//!
//! # A plural message, by the English `other` form, with one form per CLDR category the
//! # language uses: zero, one, two, few, many, other.
//! [messages."Moved {count} documents to {folder}"]
//! one = "{count} document déplacé vers {folder}"
//! many = "{count} de documents déplacés vers {folder}"
//! other = "{count} documents déplacés vers {folder}"
//!
//! # Messages with a context, by context; plural messages work the same way here.
//! [contexts."document state"]
//! "Open" = "Ouvert"
//! ```
//!
//! A message the current language's catalog lacks shows in English, and so does a plural
//! message that lacks the form a number needs. English comes from the call site: the key for a
//! text message, and the `one` or `other` form, chosen by the English rules, for a plural one.
//! So the fallback order of ADR-0011 (the language, English, the key) needs no English catalog:
//! the English text and the key are the same.
//!
//! A catalog file is named by its language tag in canonical form (`pt-BR.toml`). A file name that
//! is not a well-formed tag, a `.toml` extension in another letter case and a subdirectory fail
//! the build. No catalog is shipped yet; they arrive with the languages of UX-347.
//!
//! ## The pseudo-language
//!
//! With the `pseudo` feature, [`languages`] lists `en-XA` after the real languages. Its text is
//! generated from the English text when it is looked up: letters accented, wrapped in brackets
//! and padded to about 40% longer, with placeholders, `{{` and `}}`, and the English choice of
//! plural form untouched. It needs no catalog, so it is complete for every message, and tests
//! can see at once which text went through `tr!` and whether layout survives longer text
//! (ARC-073). [`resolve`] finds it only by its exact tag. A crate that wants it in its tests
//! turns the feature on in its dev-dependencies:
//!
//! ```toml
//! [dev-dependencies]
//! firecraft-i18n = { workspace = true, features = ["pseudo"] }
//! ```
//!
//! ```
//! # #[cfg(feature = "pseudo")] {
//! use firecraft_i18n::{language, tr, with_language};
//!
//! let pseudo = language("en-XA").expect("the `pseudo` feature is on");
//! let text = with_language(pseudo, || tr!("Connected to {project}", project = "shop-prod"));
//! assert_eq!(text, "[Çöññéçţéð ţö shop-prod ······]");
//! # }
//! ```
//!
//! ## Keys translated later
//!
//! Text written in one place and shown in another, such as a command's title, is a [`Key`] made
//! with [`key!`] from a literal and turned into the current language with [`translate`], with the
//! same fallback as `tr!` (see the [`key`] module).
//!
//! ## The current language
//!
//! [`set_language`] changes it for the whole program at once (UX-347); [`resolve`] finds
//! the best available language for the system's language tag; [`with_language`] overrides it for
//! one thread for the length of a closure.
//!
//! The current language is one process-wide atomic value rather than a parameter, because `tr!`
//! is called from deep inside interface code on every frame, and threading a language through
//! every function of the `ui` crate would burden nearly all of them for a value the user changes
//! perhaps once. The atomic needs no lock, behaves the same in the browser and on the desktop,
//! and the next frame sees a change. Tests use [`with_language`], which takes precedence for
//! its thread, so tests running in parallel never see each other's language (QA-060).
//!
//! ## The catalog checker
//!
//! With the `checker` feature, the module `checker` finds every `tr!` call and every `key!`
//! literal in Rust sources and checks the catalogs against them (UX-348).

mod catalog;
#[cfg(any(test, feature = "checker"))]
pub mod checker;
pub mod key;
mod language;
mod number;
mod placeholder;
mod plural;
#[cfg(feature = "pseudo")]
mod pseudo;

pub use key::{Key, KeyText, translate};
pub use language::with_language;
pub use language::{Language, current_language, language, languages, resolve, set_language};
pub use number::{digits_are_grouped, group_digits, number};
pub use plural::{Category, Count};

/// The tables the build script writes from `catalogs/`.
mod compiled {
    use crate::catalog::Catalog;
    use crate::language::Language;

    include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));
}

/// Test catalogs from `test-catalogs/`: a Polish one, for a language with four plural forms,
/// and a deliberately broken French one for the checker. Only the `test-catalogs` feature, which
/// the crate's own tests turn on, compiles them; they are never shipped.
#[cfg(all(test, feature = "test-catalogs"))]
mod test_catalogs {
    use crate::catalog::Catalog;
    use crate::language::Language;

    include!(concat!(env!("OUT_DIR"), "/test_catalogs.rs"));
}

/// Translates a message into the current language. See the [crate documentation](crate) for
/// the call forms.
///
/// Each of these is a compile error, which names the placeholder or argument concerned:
///
/// ```compile_fail
/// # use firecraft_i18n::tr;
/// let project = "shop-prod";
/// let _ = tr!("Connected", project = project); // an argument without a placeholder
/// ```
///
/// ```compile_fail
/// # use firecraft_i18n::tr;
/// let project = "shop-prod";
/// let _ = tr!("Connected to {project", project = project); // a malformed placeholder
/// ```
///
/// ```compile_fail
/// # use firecraft_i18n::tr;
/// let (count, folder) = (2, "archive");
/// // The `one` form may leave out `{count}`, but not `{folder}`.
/// let _ = tr!(
///     one: "Moved one document",
///     other: "Moved {count} documents to {folder}",
///     count = count,
///     folder = folder,
/// );
/// ```
///
/// ```compile_fail
/// # use firecraft_i18n::tr;
/// let _ = tr!(one: "Moved one document", other: "Moved {count} documents"); // no count
/// ```
///
/// ```compile_fail,E0080
/// # use firecraft_i18n::tr;
/// // A placeholder name is ASCII letters, digits and `_`, although Rust accepts `größe` as an
/// // argument name: "tr!: a placeholder name may contain only ASCII letters, digits and `_`".
/// let _ = tr!("Größe {größe}", größe = 1);
/// ```
///
/// ```compile_fail,E0080
/// # use firecraft_i18n::tr;
/// // The helper behind `tr!` is not called directly, but it still checks placeholders.
/// let _ = firecraft_i18n::__tr!(@text "", "Connected to {project}");
/// ```
///
/// ```compile_fail
/// # use firecraft_i18n::tr;
/// let n = 2;
/// // `count` selects a plural form, so a message with a count must use the plural call form.
/// let _ = tr!("Delete {count} documents", count = n);
/// ```
#[macro_export]
macro_rules! tr {
    (
        context: $context:literal,
        one: $one:literal,
        other: $other:literal,
        count = $count:expr
        $(, $name:ident = $value:expr)* $(,)?
    ) => {{
        const _: () = {
            let diagnosis = $crate::__private::check_context($context);
            ::core::assert!(diagnosis.is_ok(), "{}", diagnosis.message().as_str());
        };
        $crate::__tr!(@plural $context, $one, $other, $count $(, $name = $value)*)
    }};
    (
        one: $one:literal,
        other: $other:literal,
        count = $count:expr
        $(, $name:ident = $value:expr)* $(,)?
    ) => {
        $crate::__tr!(@plural "", $one, $other, $count $(, $name = $value)*)
    };
    (context: $context:literal, $key:literal $(, $name:ident = $value:expr)* $(,)?) => {{
        const _: () = {
            let diagnosis = $crate::__private::check_context($context);
            ::core::assert!(diagnosis.is_ok(), "{}", diagnosis.message().as_str());
        };
        $crate::__tr!(@text $context, $key $(, $name = $value)*)
    }};
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::__tr!(@text "", $key $(, $name = $value)*)
    };
}

/// The internal arms of [`tr!`], after it has checked the context. Not part of the public
/// interface: calling it directly would skip that check, and the catalog checker reports a call
/// that does not come from `tr!` itself.
#[doc(hidden)]
#[macro_export]
macro_rules! __tr {
    (@text $context:literal, $key:literal $(, $name:ident = $value:expr)*) => {{
        const _: () = {
            let diagnosis = $crate::__private::check_text($key, &[$(::core::stringify!($name)),*]);
            ::core::assert!(diagnosis.is_ok(), "{}", diagnosis.message().as_str());
        };
        $crate::__private::text(
            $context,
            $key,
            &[$((::core::stringify!($name), &$value as &dyn ::core::fmt::Display)),*],
        )
    }};
    (@plural $context:literal, $one:literal, $other:literal, $count:expr
        $(, $name:ident = $value:expr)*) => {{
        const _: () = {
            let diagnosis = $crate::__private::check_plural(
                $one,
                $other,
                &["count" $(, ::core::stringify!($name))*],
            );
            ::core::assert!(diagnosis.is_ok(), "{}", diagnosis.message().as_str());
        };
        let count = $count;
        let shown = $crate::number(count);
        $crate::__private::plural(
            $context,
            $one,
            $other,
            $crate::Count::operands(count),
            &[
                ("count", &shown as &dyn ::core::fmt::Display)
                $(, (::core::stringify!($name), &$value as &dyn ::core::fmt::Display))*
            ],
        )
    }};
}

/// What `tr!` expands to. Not part of the public interface.
#[doc(hidden)]
pub mod __private {
    use core::fmt::Display;

    use icu_plurals::PluralOperands;

    pub use crate::placeholder::{check_context, check_plural, check_text};

    use crate::catalog::Message;
    use crate::language::{Language, current_language};
    use crate::placeholder::render;
    use crate::plural::{Category, category};

    /// A text message: the current language's translation, or the English key.
    #[must_use]
    pub fn text(context: &str, key: &'static str, args: &[(&str, &dyn Display)]) -> String {
        text_in(current_language(), context, key, args)
    }

    pub(crate) fn text_in(
        language: Language,
        context: &str,
        key: &'static str,
        args: &[(&str, &dyn Display)],
    ) -> String {
        #[cfg(feature = "pseudo")]
        if language.catalog.pseudo {
            return render(&crate::pseudo::pattern(key), args);
        }
        let pattern = match language.catalog.lookup(context, key) {
            Some(Message::Text(translation)) => translation,
            _ => key,
        };
        render(pattern, args)
    }

    /// A plural message: the form the count needs in the current language, or else the English
    /// form it needs.
    #[must_use]
    pub fn plural(
        context: &str,
        one: &'static str,
        other: &'static str,
        count: PluralOperands,
        args: &[(&str, &dyn Display)],
    ) -> String {
        plural_in(current_language(), context, one, other, count, args)
    }

    pub(crate) fn plural_in(
        language: Language,
        context: &str,
        one: &'static str,
        other: &'static str,
        count: PluralOperands,
        args: &[(&str, &dyn Display)],
    ) -> String {
        let english = || match category(Language::ENGLISH.tag(), count) {
            Category::One => one,
            _ => other,
        };
        // The pseudo-language takes the English form and generates its text from it.
        #[cfg(feature = "pseudo")]
        if language.catalog.pseudo {
            return render(&crate::pseudo::pattern(english()), args);
        }
        let translated = match language.catalog.lookup(context, other) {
            Some(Message::Plural(forms)) => forms.get(category(language.tag(), count)),
            _ => None,
        };
        render(translated.unwrap_or_else(english), args)
    }
}

/// The build script's rules for catalog file names, included here so that the tests can check
/// each rule without running a build.
#[cfg(test)]
#[path = "../build/rules.rs"]
mod build_rules;

#[cfg(test)]
#[cfg(feature = "test-catalogs")]
mod properties;

/// The property tests read the test catalogs, so they compile only with the `test-catalogs`
/// feature, which the crate's dev-dependency on itself turns on for every test build. Should
/// that line of `Cargo.toml` go, this test fails and says so, rather than the properties
/// disappearing from the run without a word.
#[cfg(all(test, not(feature = "test-catalogs")))]
mod properties_need_the_test_catalogs {
    #[test]
    fn the_property_tests_are_compiled() {
        firecraft_testkit::covers!("ARC-004");
        panic!(
            "the property tests of firecraft-i18n need the `test-catalogs` feature, which the \
             crate's dev-dependency on itself should turn on (see its Cargo.toml); run \
             `cargo test -p firecraft-i18n --features test-catalogs`"
        );
    }
}

#[cfg(test)]
mod tests;
