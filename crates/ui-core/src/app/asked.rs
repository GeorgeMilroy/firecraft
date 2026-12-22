//! What a refusal for want of a confirmation asks for (SEC-059): its facts `confirm` and
//! `confirm_with` are two lists of one item per confirmation still missing.

use firecraft_engine::CONFIRMATION_REQUIRED;
use firecraft_model::Error;

/// The texts of the list `name` of `error`, a refusal for want of a confirmation, the empty text
/// where the other list applies; `None` for another error, and when an item is a number.
pub fn asked(error: &Error, name: &str) -> Option<Vec<&'static str>> {
    if error.code() != CONFIRMATION_REQUIRED {
        return None;
    }
    error
        .fact(name)?
        .as_list()?
        .iter()
        .map(firecraft_model::FactItem::as_text)
        .collect()
}

/// The one text of the list `name`, when a single confirmation is missing and this list names it.
pub fn asked_one(error: &Error, name: &str) -> Option<&'static str> {
    match asked(error, name)?.as_slice() {
        [text] if !text.is_empty() => Some(text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use firecraft_engine::CONFIRMATION_REQUIRED;
    use firecraft_model::{Category, Error, FactItem, error_code, text};
    use firecraft_testkit::covers;

    use super::{asked, asked_one};

    #[test]
    fn only_the_two_lists_of_a_confirmation_refusal_are_read() {
        covers!("SEC-131");
        let of = |items: Vec<FactItem>| {
            Error::new(Category::InvalidInput, CONFIRMATION_REQUIRED)
                .with_fact(text!("confirm"), items)
        };
        let one = of(vec![text!("erase").into()]);
        assert_eq!(asked(&one, "confirm"), Some(vec!["erase"]));
        assert_eq!(asked_one(&one, "confirm"), Some("erase"));
        assert_eq!(asked(&one, "confirm_with"), None);
        let two = of(vec![text!("erase").into(), text!("").into()]);
        assert_eq!(asked(&two, "confirm"), Some(vec!["erase", ""]));
        assert_eq!(asked_one(&two, "confirm"), None);
        assert_eq!(asked_one(&of(vec![text!("").into()]), "confirm"), None);
        // A number is the confirmation of a large read, which these words do not describe.
        assert_eq!(asked(&of(vec![1000_u64.into()]), "confirm"), None);
        let other = Error::new(Category::InvalidInput, error_code!("test.other"))
            .with_fact(text!("confirm"), vec![text!("erase").into()]);
        assert_eq!(asked(&other, "confirm"), None);
    }
}
