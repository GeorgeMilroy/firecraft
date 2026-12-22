use std::fs;
use std::path::{Path, PathBuf};

use firecraft_testkit::covers;

use super::{Call, Message, Problem, check_sources, find_calls, is_tr_macro, parse_call};
use crate::catalog::{Catalog, Entry, Forms, Message as Translation};
use crate::plural::Category;
use crate::{Language, languages, test_catalogs};

fn test_language(tag: &str) -> Language {
    test_catalogs::LANGUAGES
        .iter()
        .copied()
        .find(|language| language.tag() == tag)
        .expect("the test catalog is compiled in")
}

/// Every `.rs` file under `src/`, as (path relative to the crate, text).
fn crate_sources() -> Vec<(String, String)> {
    fn visit(dir: &Path, root: &Path, found: &mut Vec<(String, String)>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .expect("the source directory is readable")
            .map(|entry| entry.expect("a directory entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                visit(&path, root, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = fs::read_to_string(&path).expect("a source file is readable");
                let name = path
                    .strip_prefix(root)
                    .expect("under the crate")
                    .display()
                    .to_string()
                    .replace('\\', "/");
                found.push((name, text));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    visit(&root.join("src"), root, &mut found);
    found
}

#[test]
fn the_shipped_and_test_catalogs_match_the_crates_own_calls() {
    covers!("UX-348", "ARC-071");
    let sources = crate_sources();
    let borrowed: Vec<(&str, &str)> = sources
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    let mut checked: Vec<Language> = languages().to_vec();
    checked.push(test_language("pl"));
    let problems = check_sources(&borrowed, &checked);
    let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert!(shown.is_empty(), "{shown:#?}");
    // The scan did find the calls: the tests in src/tests.rs alone use eight messages.
    let calls: usize = borrowed
        .iter()
        .map(|(file, text)| find_calls(file, text).expect("readable").0.len())
        .sum();
    assert!(calls >= 8, "found only {calls} tr! calls");
}

/// A small program and the broken French test catalog: every kind of catalog problem, once.
#[test]
fn a_broken_catalog_fails_with_every_problem_named() {
    covers!("UX-348");
    let source = r#"
        fn screen(project: &str, n: usize) {
            let _ = tr!("Open");
            let _ = tr!("Connected to {project}", project = project);
            let _ = tr!("Settings");
            let _ = tr!(
                one: "Moved {count} document to {folder}",
                other: "Moved {count} documents to {folder}",
                count = n,
                folder = "archive",
            );
            let _ = tr!(context: "document state", "Open");
        }
    "#;
    let french = test_language("fr");
    let problems = check_sources(&[("screen.rs", source)], &[french]);
    let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert_eq!(
        shown,
        [
            "fr: \"Connected to {project}\": the placeholders differ from English: English has \
             {project}, the translation has {projet}",
            "fr: \"Moved {count} documents to {folder}\" has the plural form `two`, which this \
             language never uses",
            "fr: \"Moved {count} documents to {folder}\" lacks the plural form `many`, which this \
             language needs",
            "fr: \"No longer shown\" is not used by any tr! call",
            "fr: \"Open\" is plain text in the source but plural in the catalog",
            "fr: \"Settings\": malformed placeholder; write {name}, or {{ and }} for a literal \
             brace",
            "fr: \"Open\" (context \"document state\") is missing from a catalog marked complete",
        ]
    );
    assert!(problems.contains(&Problem::MissingForm {
        language: String::from("fr"),
        context: String::new(),
        key: String::from("Moved {count} documents to {folder}"),
        form: Category::Many,
    }));
}

/// A catalog of a language CLDR does not know, and a plural message translated as plain text.
static NO_RULES: Catalog = Catalog {
    tag: "not a tag",
    name: "None",
    complete: false,
    reviewed: false,
    pseudo: false,
    default_for_language: false,
    entries: &[Entry {
        context: "",
        key: "{count} items",
        message: Translation::Text("{count}"),
    }],
};

#[test]
fn a_language_without_plural_rules_and_a_plural_translated_as_text_are_reported() {
    covers!("UX-348");
    let source = r#"tr!(one: "{count} item", other: "{count} items", count = n);"#;
    let problems = check_sources(&[("x.rs", source)], &[Language { catalog: &NO_RULES }]);
    assert_eq!(
        problems.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "not a tag: no CLDR plural rules for this language tag",
            "not a tag: \"{count} items\" is plural in the source but plain text in the catalog",
        ]
    );
}

/// A Polish catalog whose plural forms each get their placeholders wrong in a different way.
static PER_FORM: Catalog = Catalog {
    tag: "pl",
    name: "Polski",
    complete: false,
    reviewed: false,
    pseudo: false,
    default_for_language: false,
    entries: &[Entry {
        context: "",
        key: "Moved {count} documents to {folder}",
        message: Translation::Plural(Forms {
            zero: None,
            // `{count}` may be left out; `{folder}` may not.
            one: Some("Przeniesiono dokument"),
            two: None,
            few: Some("Przeniesiono dokumenty do {folder}"),
            many: Some("Przeniesiono {count} dokumentów do {katalog}"),
            other: "Przeniesiono {count} dokumentu do {folder}",
        }),
    }],
};

#[test]
fn placeholder_differences_are_reported_per_plural_form() {
    covers!("UX-348");
    let source = r#"
        tr!(one: "Moved {count} document to {folder}", other: "Moved {count} documents to {folder}",
            count = n, folder = f);
    "#;
    let problems = check_sources(&[("x.rs", source)], &[Language { catalog: &PER_FORM }]);
    assert_eq!(
        problems.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "pl: \"Moved {count} documents to {folder}\", form `one`: the placeholders differ \
             from English: English has {folder}, the translation has none",
            "pl: \"Moved {count} documents to {folder}\", form `many`: the placeholders differ \
             from English: English has {folder}, the translation has {katalog}",
        ]
    );
}

#[test]
fn calls_are_found_inside_other_macros_with_their_lines() {
    covers!("UX-348");
    let source = "fn f() {\n    assert_eq!(tr!(\"Open\"), x);\n    let v = vec![\
                  firecraft_i18n::tr!(context: \"tab\", \"Close\",)];\n}\n\
                  macro_rules! tr { ($k:literal) => { $crate::tr!(@text $k) }; }\n";
    let (calls, problems) = find_calls("lib.rs", source).expect("valid tokens");
    assert_eq!(problems, []);
    assert_eq!(
        calls,
        [
            Call {
                file: String::from("lib.rs"),
                line: 2,
                message: Message {
                    context: String::new(),
                    key: String::from("Open"),
                    one: None,
                    arguments: vec![],
                },
            },
            Call {
                file: String::from("lib.rs"),
                line: 3,
                message: Message {
                    context: String::from("tab"),
                    key: String::from("Close"),
                    one: None,
                    arguments: vec![],
                },
            },
        ]
    );
}

#[test]
fn keys_are_read_as_the_compiler_reads_them() {
    covers!("UX-348");
    let message = parse_call(
        r##"one: r#"Moved "{count}" item"#, other: "Moved \"{count}\" items\u{2026}",
            count = items.iter().filter(|x| x.is_some()).count(), place = a::<B, C>(), "##
            .parse()
            .expect("tokens"),
    )
    .expect("a tr! call");
    assert_eq!(message.key, "Moved \"{count}\" items…");
    assert_eq!(message.one.as_deref(), Some("Moved \"{count}\" item"));
    assert_eq!(message.arguments, ["count", "place"]);
    assert!(message.is_plural());
}

#[test]
fn an_unreadable_call_or_source_is_reported_with_its_place() {
    covers!("UX-348");
    let (calls, problems) =
        find_calls("bad.rs", "fn f() {\n\n    tr!(one: \"a\", count = 1);\n}").expect("tokens");
    assert_eq!(calls, []);
    assert!(
        matches!(
            problems.as_slice(),
            [Problem::UnreadableCall { file, line: 3, .. }] if file == "bad.rs"
        ),
        "{problems:#?}"
    );
    assert!(
        problems[0]
            .to_string()
            .starts_with("bad.rs:3: cannot read this tr! call: ")
    );
    let unreadable = find_calls("worse.rs", "fn f() { ( }").expect_err("unbalanced");
    assert!(
        unreadable
            .to_string()
            .starts_with("worse.rs: cannot read the source: "),
        "{unreadable}"
    );
    let unterminated = find_calls("bad.rs", "fn f() {\n    let s = \"unterminated }\n")
        .expect_err("an unterminated string");
    assert_eq!(
        unterminated.to_string(),
        "bad.rs: cannot read the source: cannot parse string into token stream at line 2, \
         column 13"
    );
}

#[test]
fn one_text_used_as_plural_and_as_text_is_reported() {
    covers!("UX-348");
    let source = "tr!(\"Documents\");\n\
                  tr!(one: \"Document\", other: \"Documents\", count = n);";
    let problems = check_sources(&[("a.rs", source)], &[]);
    assert_eq!(
        problems.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [
            "\"Documents\" is a plural message at a.rs:2 and plain text at a.rs:1; a catalog can \
             translate it only one way"
        ]
    );
}

#[test]
fn the_tr_macro_is_recognised_in_a_syntax_tree() {
    covers!("ARC-074");
    let expression: syn::Expr =
        syn::parse_str("firecraft_i18n::tr!(\"Open\")").expect("an expression");
    let syn::Expr::Macro(call) = expression else {
        panic!("a macro call");
    };
    assert!(is_tr_macro(&call.mac));
    assert_eq!(parse_call(call.mac.tokens).expect("a tr! call").key, "Open");
    for (call, ours) in [
        ("tr!(\"Open\")", true),
        ("::firecraft_i18n::tr!(\"Open\")", true),
        ("crate::tr!(\"Open\")", true),
        ("format!(\"Open\")", false),
        ("other::tr!(\"Open\")", false),
        ("::tr!(\"Open\")", false),
        ("firecraft_i18n::nested::tr!(\"Open\")", false),
    ] {
        let expression: syn::Expr = syn::parse_str(call).expect("an expression");
        let syn::Expr::Macro(expression) = expression else {
            panic!("a macro call");
        };
        assert_eq!(is_tr_macro(&expression.mac), ours, "{call}");
    }
}

/// Lines of the calls `find_calls` found, with their keys.
fn found(calls: &[Call]) -> Vec<(usize, &str)> {
    calls
        .iter()
        .map(|call| (call.line, call.message.key.as_str()))
        .collect()
}

#[test]
fn calls_in_macro_rules_bodies_are_found_unless_they_take_macro_variables() {
    covers!("UX-348");
    let source = "macro_rules! title { () => { tr!(\"In macro_rules body\") }; }\n\
                  macro_rules! label { ($text:literal) => { tr!($text) }; }\n\
                  macro_rules! named {\n\
                      ($value:expr) => { tr!(\"Hello {name}\", name = $value) };\n\
                  }\n";
    let (calls, problems) = find_calls("macros.rs", source).expect("valid tokens");
    assert_eq!(found(&calls), [(1, "In macro_rules body")]);
    assert_eq!(
        problems,
        [
            Problem::MacroVariable {
                file: String::from("macros.rs"),
                line: 2,
            },
            Problem::MacroVariable {
                file: String::from("macros.rs"),
                line: 4,
            },
        ]
    );
    assert_eq!(
        problems[0].to_string(),
        "macros.rs:2: this tr! call in a macro_rules! body takes `$` variables, so its message \
         cannot be checked; pass the macro the translated text instead"
    );
    // The key used only through the macro is no longer reported unused by a catalog that
    // translates it.
    let polish = test_language("pl");
    let source = "macro_rules! open { () => { tr!(\"Open\") }; }";
    let problems = check_sources(&[("open.rs", source)], &[polish]);
    assert!(
        !problems.iter().any(|problem| matches!(
            problem,
            Problem::Unused { key, context, .. } if key == "Open" && context.is_empty()
        )),
        "{problems:#?}"
    );
}

#[test]
fn only_this_crates_tr_counts_and_a_renamed_import_is_reported() {
    covers!("UX-348");
    let source = "use firecraft_i18n::tr as t;\n\
                  use firecraft_i18n::{Language, tr as translate};\n\
                  use firecraft_i18n as i18n;\n\
                  use firecraft_i18n::tr;\n\
                  fn f(tr: u8) -> u8 {\n\
                      other::tr!(\"Not ours\");\n\
                      ::other::tr!(\"Not ours either\");\n\
                      firecraft_i18n::tr!(\"A\");\n\
                      ::firecraft_i18n::tr!(\"B\");\n\
                      crate::tr!(\"C\");\n\
                      tr!(\"D\");\n\
                      t!(\"Through the alias\");\n\
                      tr as u8\n\
                  }\n";
    let (calls, problems) = find_calls("use.rs", source).expect("valid tokens");
    assert_eq!(found(&calls), [(8, "A"), (9, "B"), (10, "C"), (11, "D")]);
    let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert_eq!(
        shown,
        [
            "use.rs:1: `tr` is imported as `t`; import `tr` under its own name, so the catalog \
             check can find its calls",
            "use.rs:2: `tr` is imported as `translate`; import `tr` under its own name, so the \
             catalog check can find its calls",
            "use.rs:3: `firecraft_i18n` is imported as `i18n`; import `firecraft_i18n` under its \
             own name, so the catalog check can find its calls",
        ]
    );
}

#[test]
fn a_direct_call_of_the_helper_macro_is_reported() {
    covers!("UX-348");
    let source = "fn f() {\n\
                      firecraft_i18n::__tr!(@text \"\", \"Unchecked\");\n\
                      __tr!(@text \"\", \"Unchecked too\");\n\
                  }\n\
                  macro_rules! tr { ($k:literal) => { $crate::__tr!(@text \"\", $k) }; }\n";
    let (calls, problems) = find_calls("helper.rs", source).expect("valid tokens");
    assert_eq!(calls, []);
    assert_eq!(
        problems,
        [
            Problem::InternalMacro {
                file: String::from("helper.rs"),
                line: 2,
            },
            Problem::InternalMacro {
                file: String::from("helper.rs"),
                line: 3,
            },
        ]
    );
    assert_eq!(
        problems[0].to_string(),
        "helper.rs:2: __tr! is the helper behind tr! and skips its checks; call tr! instead"
    );
}

/// A catalog that translates one key, for the tests of `key!`.
static KEYED: Catalog = Catalog {
    tag: "pl",
    name: "Polski",
    complete: true,
    reviewed: false,
    pseudo: false,
    default_for_language: false,
    entries: &[Entry {
        context: "",
        key: "Show app information",
        message: Translation::Text("Pokaż informacje o aplikacji"),
    }],
};

#[test]
fn key_literals_count_as_used_keys_by_the_same_path_rules() {
    covers!("UX-348");
    let keyed = Language { catalog: &KEYED };
    // Used through `key!` only: neither unused nor missing from the complete catalog.
    let source = "const TITLE: Key = key!(\"Show app information\");";
    assert_eq!(check_sources(&[("meta.rs", source)], &[keyed]), []);
    // Written through another path, it is another macro, so the catalog entry is unused and the
    // complete catalog lacks nothing.
    let other = "const TITLE: Key = other::key!(\"Show app information\");";
    let shown: Vec<String> = check_sources(&[("meta.rs", other)], &[keyed])
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(
        shown,
        ["pl: \"Show app information\" is not used by any tr! call"]
    );

    let source = "use firecraft_i18n::key as k;\n\
                  fn f() {\n\
                      firecraft_i18n::key!(\"A\");\n\
                      ::firecraft_i18n::key!(\"B\");\n\
                      crate::key!(\"C\");\n\
                      key!(\"D\");\n\
                      key!(concat!(\"E\", \"F\"));\n\
                  }\n\
                  macro_rules! titled { ($t:literal) => { key!($t) }; }\n";
    let (calls, problems) = find_calls("keys.rs", source).expect("valid tokens");
    assert_eq!(found(&calls), [(3, "A"), (4, "B"), (5, "C"), (6, "D")]);
    assert!(calls.iter().all(|call| !call.message.is_plural()
        && call.message.arguments.is_empty()
        && call.message.context.is_empty()));
    let shown: Vec<String> = problems.iter().map(ToString::to_string).collect();
    assert_eq!(shown.len(), 3, "{shown:#?}");
    assert!(
        shown[0].starts_with("keys.rs:1: `key` is imported as `k`"),
        "{shown:#?}"
    );
    assert!(
        shown[1].starts_with("keys.rs:7: cannot read this tr! call"),
        "{shown:#?}"
    );
    assert_eq!(
        problems[2],
        Problem::MacroVariable {
            file: String::from("keys.rs"),
            line: 9,
        }
    );
}
