//! Translation keys that are carried as values and translated later: [`Key`], [`key!`] and
//! [`translate`].
//!
//! [`tr!`](crate::tr) translates where it is written. Some English text is written in one place
//! and shown in another: the title and summary a command declares are read by the CLI and the
//! interface, which do not know them in advance. Such text is a [`Key`], made with [`key!`] where
//! it is written, and turned into the current language with [`translate`] where it is shown:
//!
//! ```
//! use firecraft_i18n::{Key, key, translate};
//!
//! const TITLE: Key = key!("Show app information");
//! assert_eq!(translate(TITLE), "Show app information");
//! assert_eq!(TITLE.english(), "Show app information");
//! ```
//!
//! A [`Key`] can only be built from a string literal, so that the catalog checker, which reads
//! the sources, sees every key a catalog must translate. It is built the way `firecraft-model`
//! builds its static text: [`Key::new`] takes no value, only a type whose associated constant
//! [`KeyText::TEXT`] holds the text, and an associated constant is fixed while compiling. [`key!`]
//! accepts nothing but a literal, and checks it the way `tr!` checks a message that takes no
//! arguments:
//!
//! ```compile_fail
//! use firecraft_i18n::key;
//!
//! let title = String::from("Show app information");
//! let _ = key!(title.as_str());
//! ```
//!
//! ```compile_fail,E0080
//! use firecraft_i18n::key;
//!
//! // `translate` has no arguments to put in a placeholder.
//! let _ = key!("Connected to {project}");
//! ```
//!
//! A hand-written implementation of [`KeyText`] is still compile-time text, but the checker
//! counts only `key!` literals, so keys are always written with the macro.

use core::fmt;

use crate::__private;

/// A type that names one translation key. Implement it through [`key!`].
pub trait KeyText {
    /// The English text, which is the key. A constant, so it is fixed while compiling.
    const TEXT: &'static str;
}

/// English text to translate later. See the [module documentation](self).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(&'static str);

impl Key {
    /// The key [`KeyText::TEXT`] of `K` names. [`key!`] is the way to call it.
    #[must_use]
    pub const fn new<K: KeyText>() -> Self {
        Self(K::TEXT)
    }

    /// The English text, which is also the key.
    #[must_use]
    pub const fn english(self) -> &'static str {
        self.0
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Key").field(&self.0).finish()
    }
}

/// `key` in the current language, with the fallback of [`tr!`](crate::tr): the translation when
/// the current language's catalog has one, and the English text otherwise.
#[must_use]
pub fn translate(key: Key) -> String {
    __private::text("", key.0, &[])
}

/// Makes a [`Key`] from a string literal. Usable in constants.
///
/// ```
/// use firecraft_i18n::{Key, key};
///
/// const SUMMARY: Key = key!("Shows the version of this program.");
/// assert_eq!(SUMMARY.english(), "Shows the version of this program.");
/// ```
#[macro_export]
macro_rules! key {
    ($key:literal) => {{
        struct KeyLiteral;
        impl $crate::KeyText for KeyLiteral {
            const TEXT: &'static str = {
                let diagnosis = $crate::__private::check_text($key, &[]);
                ::core::assert!(diagnosis.is_ok(), "{}", diagnosis.message().as_str());
                $key
            };
        }
        $crate::Key::new::<KeyLiteral>()
    }};
}
