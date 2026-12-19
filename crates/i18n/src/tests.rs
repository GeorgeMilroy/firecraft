//! `tr!` from the call to the text, in English, the pseudo-language and the Polish and French
//! test catalogs. Every test sets its language with `with_language`, so tests sharing a process
//! never see each other's language (QA-060).

use firecraft_testkit::covers;

use crate::language::{Language, with_language};
use crate::{language, test_catalogs};

fn pseudo() -> Language {
    language("en-XA").expect("the pseudo-language is compiled in")
}

fn test_language(tag: &str) -> Language {
    test_catalogs::LANGUAGES
        .iter()
        .copied()
        .find(|language| language.tag() == tag)
        .expect("the test catalog is compiled in")
}

/// Every call form, so that each language's tests read the same.
fn moved(count: u64) -> String {
    tr!(
        one: "Moved {count} document to {folder}",
        other: "Moved {count} documents to {folder}",
        count = count,
        folder = "archive",
    )
}

fn delete(count: u64) -> String {
    tr!(one: "Delete this document", other: "Delete these {count} documents", count = count)
}

fn selected(count: usize) -> String {
    tr!(
        context: "selection",
        one: "{count} document selected",
        other: "{count} documents selected",
        count = count
    )
}

#[test]
fn english_is_the_text_at_the_call_site() {
    covers!("ARC-070", "ARC-071", "PRD-018");
    with_language(Language::ENGLISH, || {
        let project = String::from("shop-prod");
        assert_eq!(tr!("Open"), "Open");
        assert_eq!(tr!(context: "document state", "Open"), "Open");
        assert_eq!(
            tr!("Connected to {project}", project = project),
            "Connected to shop-prod"
        );
        assert_eq!(tr!("Fields look like {{name}}"), "Fields look like {name}");
        assert_eq!(moved(1), "Moved 1 document to archive");
        assert_eq!(moved(0), "Moved 0 documents to archive");
        assert_eq!(moved(2), "Moved 2 documents to archive");
        assert_eq!(delete(1), "Delete this document");
        assert_eq!(delete(7), "Delete these 7 documents");
        assert_eq!(selected(1), "1 document selected");
    });
}

#[test]
fn arguments_are_any_display_value_and_evaluated_once() {
    covers!("ARC-071");
    with_language(Language::ENGLISH, || {
        let mut evaluations: u32 = 0;
        let mut next = || {
            evaluations = evaluations.saturating_add(1);
            evaluations
        };
        assert_eq!(
            tr!(
                one: "Moved {count} document to {folder}",
                other: "Moved {count} documents to {folder}",
                count = next(),
                folder = format!("{}/{}", "orders", 2026),
            ),
            "Moved 1 document to orders/2026"
        );
        assert_eq!(evaluations, 1);
        assert_eq!(
            tr!("Connected to {project}", project = 'x'),
            "Connected to x"
        );
        // Signed counts take the form of their absolute value.
        assert_eq!(delete_signed(-1), "Delete this document");
    });
}

fn delete_signed(count: i32) -> String {
    tr!(one: "Delete this document", other: "Delete these {count} documents", count = count)
}

#[test]
fn the_pseudo_language_translates_every_call_form() {
    covers!("ARC-070", "ARC-071", "UX-347");
    with_language(pseudo(), || {
        assert_eq!(tr!("Open"), "[Öpéñ ··]");
        assert_eq!(
            tr!(context: "document state", "Open"),
            "[Öpéñ, ñöţ çļöšéð ······]"
        );
        assert_eq!(
            tr!("Connected to {project}", project = "shop-prod"),
            "[Çöññéçţéð ţö shop-prod ········]"
        );
        assert_eq!(
            tr!("Fields look like {{name}}"),
            "[Fîéļðš ļööķ ļîķé {ñámé} ·········]"
        );
        assert_eq!(moved(1), "[Mövéð 1 ðöçüméñţ ţö archive ·············]");
        assert_eq!(moved(3), "[Mövéð 3 ðöçüméñţš ţö archive ·············]");
        assert_eq!(delete(1), "[Ðéļéţé ţĥîš ðöçüméñţ ·······]");
        assert_eq!(selected(2), "[2 ðöçüméñţš šéļéçţéð ··········]");
    });
}

#[test]
fn polish_selects_among_four_forms() {
    covers!("ARC-071", "UX-347");
    with_language(test_language("pl"), || {
        assert_eq!(moved(1), "Przeniesiono 1 dokument do archive");
        assert_eq!(moved(3), "Przeniesiono 3 dokumenty do archive");
        assert_eq!(moved(22), "Przeniesiono 22 dokumenty do archive");
        assert_eq!(moved(5), "Przeniesiono 5 dokumentów do archive");
        assert_eq!(moved(112), "Przeniesiono 112 dokumentów do archive");
        assert_eq!(delete(1), "Usuń ten dokument");
        assert_eq!(delete(24), "Usuń te 24 dokumenty");
        assert_eq!(selected(25), "Zaznaczono 25 dokumentów");
        assert_eq!(tr!(context: "document state", "Open"), "Otwarty");
        assert_eq!(tr!("Open"), "Otwórz");
    });
}

#[test]
fn a_message_the_catalog_lacks_falls_back_to_english() {
    covers!("UX-347", "PRD-018");
    with_language(test_language("pl"), || {
        assert_eq!(tr!("Settings"), "Settings");
        assert_eq!(tr!("Fields look like {{name}}"), "Fields look like {name}");
    });
}

#[test]
fn a_translation_that_cannot_serve_the_call_falls_back_to_english() {
    covers!("UX-347");
    with_language(test_language("fr"), || {
        // The French test catalog lacks `many`, which a million needs.
        assert_eq!(moved(1_000_000), "Moved 1000000 documents to archive");
        assert_eq!(moved(1), "1 document déplacé vers archive");
        // It translates "Open" as a plural message, but the call is plain text.
        assert_eq!(tr!("Open"), "Open");
        // A wrong placeholder or a stray brace stays visible rather than failing.
        assert_eq!(
            tr!("Connected to {project}", project = "shop-prod"),
            "Connecté à {projet}"
        );
        assert_eq!(tr!("Settings"), "Paramètres {");
    });
}

#[test]
fn a_language_change_applies_to_the_next_call() {
    covers!("UX-347", "UX-061");
    let mut shown = Vec::new();
    for language in [
        Language::ENGLISH,
        pseudo(),
        test_language("pl"),
        Language::ENGLISH,
    ] {
        with_language(language, || shown.push(tr!("Open")));
    }
    assert_eq!(shown, ["Open", "[Öpéñ ··]", "Otwórz", "Open"]);
}
