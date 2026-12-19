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
//! A pseudo-language (`pseudo = true` in `[language]`) is for tests and is never chosen by
//! [`resolve`] except by its exact tag.
//!
//! The only catalog shipped today is `en-XA`, an artificial pseudo-language with accented text
//! about 40% longer than English, for testing lookup and, later, layout (ARC-073).
//!
//! ## The current language
//!
//! [`set_language`] changes it for the whole program at once (UX-347, UX-061); [`resolve`] finds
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
//! With the `checker` feature, the module `checker` finds every `tr!` call in Rust sources and
//! checks the catalogs against them (UX-348).

mod catalog;
#[cfg(any(test, feature = "checker"))]
pub mod checker;
mod language;
mod placeholder;
mod plural;

pub use language::with_language;
pub use language::{Language, current_language, language, languages, resolve, set_language};
pub use plural::{Category, Count};

/// The tables the build script writes from `catalogs/`.
mod compiled {
    use crate::catalog::{Catalog, Entry, Forms, Message};
    use crate::language::Language;

    include!(concat!(env!("OUT_DIR"), "/catalogs.rs"));
}

/// Test catalogs from `test-catalogs/`: a Polish one, for a language with four plural forms,
/// and a deliberately broken French one for the checker. They are never shipped.
#[cfg(test)]
mod test_catalogs {
    use crate::catalog::{Catalog, Entry, Forms, Message};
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
        $crate::tr!(@plural $context, $one, $other, $count $(, $name = $value)*)
    }};
    (
        one: $one:literal,
        other: $other:literal,
        count = $count:expr
        $(, $name:ident = $value:expr)* $(,)?
    ) => {
        $crate::tr!(@plural "", $one, $other, $count $(, $name = $value)*)
    };
    (context: $context:literal, $key:literal $(, $name:ident = $value:expr)* $(,)?) => {{
        const _: () = {
            let diagnosis = $crate::__private::check_context($context);
            ::core::assert!(diagnosis.is_ok(), "{}", diagnosis.message().as_str());
        };
        $crate::tr!(@text $context, $key $(, $name = $value)*)
    }};
    ($key:literal $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::tr!(@text "", $key $(, $name = $value)*)
    };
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
        $crate::__private::plural(
            $context,
            $one,
            $other,
            $crate::Count::operands(count),
            &[
                ("count", &count as &dyn ::core::fmt::Display)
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
        let translated = match language.catalog.lookup(context, other) {
            Some(Message::Plural(forms)) => forms.get(category(language.tag(), count)),
            _ => None,
        };
        let pattern =
            translated.unwrap_or_else(|| match category(Language::ENGLISH.tag(), count) {
                Category::One => one,
                _ => other,
            });
        render(pattern, args)
    }
}

#[cfg(test)]
mod tests;
