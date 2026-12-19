//! `tr!` from the call to the text, in English, the pseudo-language and the Polish and French
//! test catalogs. Every test sets its language with `with_language`, so tests sharing a process
//! never see each other's language (QA-060).

use firecraft_testkit::covers;

use crate::language::{Language, with_language};
use crate::{language, test_catalogs};

fn pseudo() -> Language {
    language("en-XA").expect("the `pseudo` feature is on in tests")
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
    covers!("ARC-071", "PRD-018");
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
fn the_pseudo_language_generates_every_call_form_from_english() {
    covers!("ARC-071", "UX-347", "PRD-018");
    with_language(pseudo(), || {
        assert_eq!(tr!("Open"), "[Öþéñ ·]");
        // A context changes nothing: the text is made from the English text.
        assert_eq!(tr!(context: "document state", "Open"), "[Öþéñ ·]");
        assert_eq!(
            tr!("Connected to {project}", project = "shop-prod"),
            "[Çöññéçţéð ţö shop-prod ······]"
        );
        assert_eq!(
            tr!("Fields look like {{name}}"),
            "[Fîéļðš ļööķ ļîķé {ñámé} ·······]"
        );
        // The English rules choose the form: `one` for 1, `other` for 0 and 3.
        assert_eq!(moved(1), "[Mövéð 1 ðöçüméñţ ţö archive ···········]");
        assert_eq!(moved(0), "[Mövéð 0 ðöçüméñţš ţö archive ···········]");
        assert_eq!(moved(3), "[Mövéð 3 ðöçüméñţš ţö archive ···········]");
        assert_eq!(delete(1), "[Ðéļéţé ţĥîš ðöçüméñţ ·····]");
        assert_eq!(selected(2), "[2 ðöçüméñţš šéļéçţéð ········]");
        // A message no catalog has ever seen is translated too, so the pseudo-language is
        // complete without upkeep.
        assert_eq!(
            tr!("Written today, {name}", name = "Ada"),
            "[Ŵŕîţţéñ ţöðáý, Ada ······]"
        );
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
    covers!("UX-347");
    let mut shown = Vec::new();
    for language in [
        Language::ENGLISH,
        pseudo(),
        test_language("pl"),
        Language::ENGLISH,
    ] {
        with_language(language, || shown.push(tr!("Open")));
    }
    assert_eq!(shown, ["Open", "[Öþéñ ·]", "Otwórz", "Open"]);
}

/// A new, empty directory for one test, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("firecraft-i18n-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a scratch directory");
        Self(path)
    }

    fn file(&self, name: &str) -> &Self {
        std::fs::write(self.0.join(name), "").expect("a scratch file");
        self
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_catalog_directory_holds_only_catalogs_and_other_files() {
    covers!("UX-348");
    let fine = Scratch::new("fine");
    fine.file("README.md").file("fr.toml").file("de.toml");
    let files = crate::build_rules::catalog_files(&fine.0).expect("a valid directory");
    let names: Vec<String> = files
        .iter()
        .map(|path| {
            path.file_name()
                .expect("a file")
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, ["de.toml", "fr.toml"]);

    let upper = Scratch::new("upper");
    upper.file("fr.toml").file("de.TOML");
    let error = crate::build_rules::catalog_files(&upper.0).expect_err("an upper-case extension");
    assert!(error.contains("de.TOML"), "{error}");
    assert!(
        error.ends_with("write the extension of a catalog in lower case, `.toml`"),
        "{error}"
    );

    let nested = Scratch::new("nested");
    std::fs::create_dir(nested.0.join("old")).expect("a subdirectory");
    let error = crate::build_rules::catalog_files(&nested.0).expect_err("a subdirectory");
    assert!(error.contains("old"), "{error}");
    assert!(
        error.contains("a catalog directory holds no subdirectories"),
        "{error}"
    );
}

#[test]
fn a_catalog_is_named_by_a_well_formed_language_tag() {
    covers!("UX-348");
    let tag = |name: &str| crate::build_rules::file_tag(std::path::Path::new(name));
    assert_eq!(
        tag("pt-BR.toml"),
        Ok((String::from("pt-BR"), String::from("pt")))
    );
    assert_eq!(
        tag("zh-Hant.toml"),
        Ok((String::from("zh-Hant"), String::from("zh")))
    );
    assert_eq!(
        tag("es-419.toml"),
        Ok((String::from("es-419"), String::from("es")))
    );
    for (name, rule) in [
        ("123.toml", "is not a well-formed BCP 47 language tag"),
        ("fr.x.toml", "is not a well-formed BCP 47 language tag"),
        ("en_US.toml", "is not a well-formed BCP 47 language tag"),
        ("pt-br.toml", "in its canonical form, `pt-BR.toml`"),
        (
            "En.toml",
            "English is the language of the keys and needs no catalog",
        ),
    ] {
        let error = tag(name).expect_err(name);
        assert!(error.starts_with(name), "{error}");
        assert!(error.contains(rule), "{error}");
    }
}

#[test]
fn a_key_translates_later_with_the_fallback_of_tr() {
    covers!("ARC-070");
    const OPEN: crate::Key = crate::key!("Open");
    const SETTINGS: crate::Key = crate::key!("Settings");
    let polish = test_language("pl");
    assert_eq!(crate::translate(OPEN), "Open");
    assert_eq!(with_language(polish, || crate::translate(OPEN)), "Otwórz");
    // Not in the Polish catalog: English, as with `tr!`.
    assert_eq!(
        with_language(polish, || crate::translate(SETTINGS)),
        "Settings"
    );
    assert_eq!(
        with_language(pseudo(), || crate::translate(OPEN)),
        with_language(pseudo(), || tr!("Open"))
    );
    assert_eq!(OPEN.english(), "Open");
    assert_eq!(format!("{OPEN:?}"), "Key(\"Open\")");
}
