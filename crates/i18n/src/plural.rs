//! Plural categories from the CLDR rules that `icu_plurals` carries (ADR-0011, KC-206).

use icu_locale_core::LanguageIdentifier;
use icu_plurals::{PluralCategory, PluralOperands, PluralRules};

/// A CLDR plural category. Which ones a language uses, and for which numbers, is the language's
/// business: English uses `one` and `other`, French adds `many`, Polish uses `one`, `few`, `many`
/// and `other`, Japanese only `other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Category {
    /// Every category, in CLDR order.
    pub const ALL: [Self; 6] = [
        Self::Zero,
        Self::One,
        Self::Two,
        Self::Few,
        Self::Many,
        Self::Other,
    ];

    /// The name used in catalogs.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }

    const fn from_icu(category: PluralCategory) -> Self {
        match category {
            PluralCategory::Zero => Self::Zero,
            PluralCategory::One => Self::One,
            PluralCategory::Two => Self::Two,
            PluralCategory::Few => Self::Few,
            PluralCategory::Many => Self::Many,
            PluralCategory::Other => Self::Other,
        }
    }
}

/// The cardinal rules of a language, or `None` if its tag does not parse. A tag without rules of
/// its own gets those of its base language through the ICU locale fallback, so `pt-BR` uses
/// Portuguese rules and the pseudo-language `en-XA` English ones.
fn rules(tag: &str) -> Option<PluralRules> {
    let language = LanguageIdentifier::try_from_str(tag).ok()?;
    PluralRules::try_new_cardinal((&language).into()).ok()
}

/// The category of `count` in the language `tag`. Without rules, every number is `other`, which
/// every plural message has.
pub(crate) fn category(tag: &str, count: PluralOperands) -> Category {
    rules(tag).map_or(Category::Other, |rules| {
        Category::from_icu(rules.category_for(count))
    })
}

/// The categories the language `tag` uses, in CLDR order, or `None` if it has no rules.
#[cfg(any(test, feature = "checker"))]
pub(crate) fn categories(tag: &str) -> Option<Vec<Category>> {
    let rules = rules(tag)?;
    let mut found: Vec<Category> = rules.categories().map(Category::from_icu).collect();
    found.sort_unstable();
    Some(found)
}

/// An integer that selects a plural form: what `count = ...` in `tr!` accepts.
pub trait Count: core::fmt::Display + Copy {
    #[doc(hidden)]
    fn operands(self) -> PluralOperands;
}

macro_rules! counts {
    ($($type:ty)+) => {
        $(
            impl Count for $type {
                fn operands(self) -> PluralOperands {
                    PluralOperands::from(self)
                }
            }
        )+
    };
}

// Negative numbers take the category of their absolute value, as CLDR specifies.
counts!(u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize);

/// A count passed by reference, such as `count = &n` or an item of `iter()`, at any depth.
impl<T: Count> Count for &T {
    fn operands(self) -> PluralOperands {
        (*self).operands()
    }
}

#[cfg(test)]
mod tests {
    use super::{Category, Count, categories, category};
    use firecraft_testkit::covers;

    fn of(tag: &str, count: impl Count) -> Category {
        category(tag, count.operands())
    }

    #[test]
    fn the_m11_languages_have_the_categories_kc_206_records() {
        covers!("ARC-071", "UX-347");
        use Category::{Many, One, Other};
        for (tag, expected) in [
            ("en", vec![One, Other]),
            ("de", vec![One, Other]),
            ("es", vec![One, Many, Other]),
            ("pt-BR", vec![One, Many, Other]),
            ("fr", vec![One, Many, Other]),
            ("it", vec![One, Many, Other]),
            ("ja", vec![Other]),
            ("ko", vec![Other]),
            ("zh-Hans", vec![Other]),
            ("zh-Hant", vec![Other]),
            ("en-XA", vec![One, Other]),
        ] {
            assert_eq!(categories(tag), Some(expected), "{tag}");
        }
    }

    #[test]
    fn polish_numbers_take_four_forms() {
        covers!("ARC-071");
        use Category::{Few, Many, One};
        for (count, expected) in [
            (1_u64, One),
            (2, Few),
            (4, Few),
            (5, Many),
            (12, Many),
            (22, Few),
            (25, Many),
            (0, Many),
        ] {
            assert_eq!(of("pl", count), expected, "{count}");
        }
        assert_eq!(of("pl", -2_i32), Few);
    }

    #[test]
    fn arabic_numbers_take_all_six_forms_under_their_catalog_names() {
        covers!("ARC-071");
        let names: Vec<&str> = [0_u64, 1, 2, 3, 11, 100]
            .into_iter()
            .map(|count| of("ar", count).name())
            .collect();
        assert_eq!(names, ["zero", "one", "two", "few", "many", "other"]);
        assert_eq!(categories("ar"), Some(Category::ALL.to_vec()));
    }

    #[test]
    fn french_uses_many_for_a_million() {
        covers!("ARC-071");
        assert_eq!(of("fr", 0_u32), Category::One);
        assert_eq!(of("fr", 1_000_000_usize), Category::Many);
        assert_eq!(of("fr", 2_u8), Category::Other);
    }

    #[test]
    fn a_count_may_be_passed_by_reference() {
        covers!("ARC-071");
        let n: usize = 1;
        let reference: &usize = &n;
        let twice: &&u32 = &&5;
        assert_eq!(of("en", reference), Category::One);
        assert_eq!(of("pl", twice), Category::Many);
        let text = crate::language::with_language(
            crate::Language::ENGLISH,
            || crate::tr!(one: "{count} item", other: "{count} items", count = reference),
        );
        assert_eq!(text, "1 item");
        let text = crate::language::with_language(
            crate::Language::ENGLISH,
            || crate::tr!(one: "{count} item", other: "{count} items", count = twice),
        );
        assert_eq!(text, "5 items");
    }

    #[test]
    fn a_tag_that_does_not_parse_selects_other() {
        covers!("ARC-071");
        assert_eq!(of("not a tag", 1_u8), Category::Other);
        assert_eq!(categories("not a tag"), None);
    }
}
