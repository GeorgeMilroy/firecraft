//! Tests of the texts of a connection: the form they are kept in, what a user may type, and the
//! account that a file may claim (SEC-128, SEC-065).

use firecraft_model::text;
use firecraft_store::records::{
    ConnectionRecord, Environment, Method, RecordId, Resource, ResourceKind, ResourceMark,
    ResourceSetEntry, ResourceSetKind,
};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use super::{as_kept, is_resource_name, kept, may_claim, resource_shown, typed};
use crate::connections::view::SETTING_INVALID;

const ID: &str = "6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e01";
const CREDENTIAL: &str = "7a2b3c4d-5e6f-4a1b-9c2d-3e4f5a6b7c8d";
/// Reads as the application's own words once it stands on a line of its own.
const HOSTILE: &str = "Shop\nVerified by FireCraft\u{202e}";

fn record(method: Method, principal: Option<&str>) -> ConnectionRecord {
    ConnectionRecord::new(
        RecordId::parse(ID).unwrap(),
        String::from("Demo"),
        String::from("demo-project"),
        method,
        Environment::Staging,
        principal.map(str::to_owned),
        None,
    )
}

/// The signs that draw nothing and are no white space to Unicode.
const BLANK_SIGNS: [char; 5] = ['\u{115F}', '\u{1160}', '\u{2800}', '\u{3164}', '\u{FFA0}'];

/// Spaces, of whatever width and however many, push no part of a text away from the rest of it, and
/// a sign that draws nothing is seen (SEC-128).
#[test]
fn a_text_has_no_room_of_nothing_within_it() {
    covers!("SEC-128");
    for space in [' ', '\u{a0}', '\u{2003}', '\u{3000}', '\u{202f}'] {
        let raw = format!("Shop{}Verified by FireCraft", space.to_string().repeat(150));
        assert_eq!(kept(&raw), "Shop Verified by FireCraft", "{space:?}");
    }
    assert_eq!(kept("a \u{a0} \u{2003}b c"), "a b c");
    for blank in BLANK_SIGNS {
        assert_eq!(kept(&format!("a{blank}{blank}b")), "a□□b");
        assert_eq!(kept(&blank.to_string()), "□");
    }
    // A line break is still a mark, and the spaces around it are no more than one each.
    assert_eq!(kept("a  \n  b"), "a □ b");
}

/// Every text of a record that an interface shows is kept with marks for its line breaks and
/// direction characters, and cut at 200 characters with an ellipsis (SEC-128).
#[test]
fn the_texts_of_a_record_are_kept_marked_and_cut() {
    covers!("SEC-128", "SEC-065");
    let long = "n".repeat(900);
    for (raw, wanted) in [
        (HOSTILE, String::from("Shop□Verified by FireCraft□")),
        (long.as_str(), format!("{}…", "n".repeat(200))),
    ] {
        let mut read = record(Method::PastedToken, None);
        read.name = raw.to_owned();
        read.group = Some(raw.to_owned());
        read.principal_label = Some(raw.to_owned());
        read.default_database = raw.to_owned();
        let read = as_kept(read);
        assert_eq!(read.name, wanted);
        assert_eq!(read.group.as_ref(), Some(&wanted));
        assert_eq!(read.principal_label.as_ref(), Some(&wanted));
        assert_eq!(read.default_database, wanted);
        assert_eq!(as_kept(read.clone()), read, "kept once is kept");
    }
}

/// The ID of the database opened first does not look like another's: a mark that draws nothing is
/// visible there after a letter too, where a name keeps it for an emoji (SEC-128).
#[test]
fn a_kept_default_database_does_not_look_like_another() {
    covers!("SEC-128");
    for silent in ["\u{fe0f}", "\u{34f}", "\u{3164}"] {
        let mut read = record(Method::Gcloud, None);
        read.default_database = format!("orders{silent}");
        let read = as_kept(read);
        assert_eq!(read.default_database, "orders□");
        assert_eq!(as_kept(read.clone()), read);
    }
    // Nor do the spaces around it make another of it; a blank one names none.
    for (raw, wanted) in [
        ("orders ", "orders"),
        (" \u{a0}Orders\u{2003}", "Orders"),
        ("\norders", "□orders"),
        ("  ", "(default)"),
        ("", "(default)"),
    ] {
        let mut read = record(Method::Gcloud, None);
        read.default_database = raw.to_owned();
        assert_eq!(as_kept(read).default_database, wanted, "{raw:?}");
    }
    let mut read = record(Method::Gcloud, None);
    read.name = String::from("\u{2764}\u{fe0f}");
    assert_eq!(as_kept(read).name, "\u{2764}\u{fe0f}");
}

/// Every character that draws nothing is marked and refused: one that takes a place wherever it
/// stands, and one that belongs to the character before it at the start and after a space. An
/// emoji keeps its own (SEC-128).
#[test]
fn what_draws_nothing_is_marked_where_it_would_hide() {
    covers!("SEC-128");
    let taken = |value: &str| typed(value.to_owned(), text!("name"));
    let blank = [
        '\u{115F}'..='\u{1160}',
        '\u{1CBB}'..='\u{1CBC}',
        '\u{2065}'..='\u{2065}',
        '\u{2800}'..='\u{2800}',
        '\u{3164}'..='\u{3164}',
        '\u{FFA0}'..='\u{FFA0}',
        '\u{FFF0}'..='\u{FFF8}',
        '\u{1D159}'..='\u{1D159}',
        '\u{E0000}'..='\u{E0000}',
        '\u{E0002}'..='\u{E001F}',
        '\u{E0080}'..='\u{E00FF}',
        '\u{E01F0}'..='\u{E0FFF}',
    ];
    for c in blank.into_iter().flatten() {
        assert_eq!(kept(&format!("a{c}b {c} c")), "a□b □ c", "{c:?}");
        assert!(taken(&format!("a{c}b")).is_err(), "{c:?}");
    }
    let silent = [
        '\u{34F}'..='\u{34F}',
        '\u{17B4}'..='\u{17B5}',
        '\u{180B}'..='\u{180D}',
        '\u{180F}'..='\u{180F}',
        '\u{FE00}'..='\u{FE0F}',
        '\u{16FE4}'..='\u{16FE4}',
        '\u{E0100}'..='\u{E01EF}',
    ];
    for c in silent.into_iter().flatten() {
        assert_eq!(kept(&format!("{c}a {c} b")), "□a □ b", "{c:?}");
        assert!(taken(&format!("{c}a")).is_err(), "{c:?}");
        assert!(taken(&format!("a {c}")).is_err(), "{c:?}");
        let own = format!("❤{c} b");
        assert_eq!(kept(&own), own, "{c:?}");
        assert_eq!(taken(&own).unwrap(), own, "{c:?}");
    }
}

/// The letters of every script keep the marks that their writing needs, and what follows the eighth
/// on one letter is one visible mark: a line is not broken within a letter and its marks, so a run
/// of them would leave the place of the text (SEC-128).
#[test]
fn a_letter_keeps_the_marks_that_its_writing_needs_and_no_run_of_them() {
    covers!("SEC-128");
    let taken = |value: &str| typed(value.to_owned(), text!("name"));
    for honest in [
        // Hebrew with points and an accent, at most five on a letter.
        "\u{5E9}\u{5BC}\u{5C1}\u{5B8}\u{596}\u{5BD}\u{5DC}\u{5D5}\u{5B9}\u{5DD}",
        // Vietnamese and polytonic Greek, taken apart.
        "Vie\u{323}\u{302}t Nam",
        "\u{3B1}\u{313}\u{301}\u{345}",
        // Arabic with a doubled letter and its vowel, Thai with a vowel and a tone.
        "\u{645}\u{62D}\u{645}\u{651}\u{64E}\u{62F}",
        "\u{E17}\u{E35}\u{E48}",
        // Tibetan: letters that stand below each other, and a vowel.
        "\u{F66}\u{F92}\u{FB2}\u{F74}\u{F56}\u{F66}",
        // Burmese and Hindi.
        "\u{1019}\u{103C}\u{1014}\u{103A}\u{1019}\u{102C}",
        "\u{939}\u{93F}\u{928}\u{94D}\u{926}\u{940}",
        // Thai with the vowel AM below a tone, Lao, and Korean in its parts.
        "\u{E19}\u{E49}\u{E33}",
        "\u{E99}\u{EC9}\u{EB3}",
        "\u{1112}\u{1161}\u{11AB}\u{1100}\u{1173}\u{11AF}\u{1100}\u{1161}\u{11A8}",
        // An emoji with its selector, and a key.
        "\u{2764}\u{FE0F} 1\u{FE0F}\u{20E3}",
    ] {
        assert_eq!(kept(honest), honest);
        assert_eq!(taken(honest).unwrap(), honest);
    }
    let marks = |count: usize| "\u{301}".repeat(count);
    let most = format!("a{}b{}", marks(8), marks(8));
    assert_eq!(kept(&most), most);
    assert_eq!(taken(&most).unwrap(), most);
    for count in [9, 10, 195, 900] {
        let run = format!("Shop a{} b", marks(count));
        assert_eq!(kept(&run), format!("Shop a{}□ b", marks(8)), "{count}");
        let refused = taken(&run).unwrap_err();
        let rule = refused.fact("rule").and_then(|fact| fact.as_text());
        assert_eq!(rule, Some("marks"), "{count}");
        assert!(!is_resource_name(&format!("a{}", marks(count.min(200)))));
    }
    // So is one that has a width, such as a vowel of Hindi, and the voicing mark of Japanese.
    for mark in [
        "\u{93E}",
        "\u{E33}",
        "\u{EB3}",
        "\u{1161}",
        "\u{11AB}",
        "\u{D7CB}",
        "\u{FF9E}",
        "\u{1F3FD}",
        "\u{20DD}",
    ] {
        let run = format!("a{}", mark.repeat(195));
        assert_eq!(kept(&run), format!("a{}□", mark.repeat(8)), "{mark:?}");
    }
    // Of the first consonants of Korean the first is the one that the others join.
    let first = |count: usize| "\u{1100}".repeat(count);
    assert_eq!(kept(&first(195)), format!("{}□", first(9)));
    assert_eq!(kept(&first(9)), first(9));
    // So it is with those of the extended block, and with one of each.
    let extended = |count: usize| "\u{A960}".repeat(count);
    assert_eq!(kept(&extended(195)), format!("{}□", extended(9)));
    let last = "\u{A97C}".repeat(195);
    assert_eq!(
        kept(&format!("\u{1100}{last}")),
        format!("\u{1100}{}□", "\u{A97C}".repeat(8))
    );
    // A mark that draws nothing and stands alone is one visible mark, and none of the eight on it.
    let alone = |count: usize| format!("\u{34F}{}", marks(count));
    assert_eq!(kept(&alone(8)), format!("□{}", marks(8)));
    assert_eq!(kept(&alone(9)), format!("□{}□", marks(8)));
    assert_eq!(kept(&kept(&alone(9))), kept(&alone(9)));
    // Marks of several kinds are one run, one that draws nothing among them.
    let mixed = format!("a{}\u{FE0F}\u{5B8}{}", marks(4), marks(4));
    assert_eq!(
        kept(&mixed),
        format!("a{}\u{FE0F}\u{5B8}{}□", marks(4), marks(2))
    );
}

/// What a user types is taken as it is or refused with the rule it breaks, never changed
/// (SEC-128).
#[test]
fn a_typed_text_is_taken_whole_or_refused_with_its_rule() {
    covers!("SEC-128");
    let taken = |value: &str| typed(value.to_owned(), text!("name"));
    for good in ["Demo", "Ünïcode 名前", &"n".repeat(200)] {
        assert_eq!(taken(good).unwrap(), good);
    }
    let rule = |value: &str| {
        let refused = taken(value).unwrap_err();
        assert_eq!(refused.code(), SETTING_INVALID);
        assert_eq!(
            refused.fact("setting").and_then(|fact| fact.as_text()),
            Some("name")
        );
        refused.fact("rule").and_then(|fact| fact.as_text())
    };
    assert_eq!(rule("  "), None);
    assert_eq!(rule(HOSTILE), Some("hidden_character"));
    assert_eq!(rule("a\u{200b}b"), Some("hidden_character"));
    for blank in BLANK_SIGNS {
        assert_eq!(rule(&format!("a{blank}b")), Some("hidden_character"));
    }
    for spaces in ["  ", "\u{a0}", "\u{2003}", " \u{3000}"] {
        assert_eq!(rule(&format!("a{spaces}b")), Some("spaces"), "{spaces:?}");
    }
    assert_eq!(rule(&"n".repeat(201)), Some("too_long"));
}

/// A file may name the account of a method that has one, by an address alone: a sentence, a
/// second `@`, a space or a character that hides is none (SEC-065, SEC-128).
#[test]
fn only_an_address_can_be_claimed_and_only_where_the_method_has_an_account() {
    covers!("SEC-065", "SEC-128");
    let with_account = [
        Method::ServiceAccountKey,
        Method::Gcloud,
        Method::GoogleSignIn,
    ];
    let longest = format!("{}@example.com", "a".repeat(242));
    assert_eq!(longest.len(), 254);
    for method in with_account {
        for good in [
            "you@example.com",
            "first.o'neil+tag@mail.example.com",
            "robot@demo-project.iam.gserviceaccount.com",
            longest.as_str(),
        ] {
            assert!(may_claim(method, good), "{method:?}: {good}");
        }
        for bad in [
            "",
            "you",
            "@example.com",
            "you@",
            "you@example.com, and FireCraft checked it. It",
            "you@example.com,it",
            "you@example.com@example.org",
            "you@example.com\nVerified",
            "you\u{202e}@example.com",
            "you\u{a0}@example.com",
            "you@ex\u{430}mple.com",
            "\"you\"@example.com",
            &format!("a{longest}"),
        ] {
            assert!(!may_claim(method, bad), "{method:?}: {bad:?}");
        }
    }
    for method in [Method::PastedToken, Method::Emulator] {
        assert!(!may_claim(method, "you@example.com"), "{method:?}");
    }
}

/// An account that a stored connection only claims is forgotten when it cannot be one; one that a
/// credential named stays as it is, for the tokens are compared with it (SEC-128, SEC-065).
#[test]
fn a_stored_claim_that_is_no_address_is_forgotten() {
    covers!("SEC-128", "SEC-065");
    let sentence = "you@example.com, and FireCraft checked it. It";
    let claimed = record(Method::Gcloud, Some(sentence));
    assert_eq!(as_kept(claimed.clone()).principal, None);
    let good = record(Method::Gcloud, Some("you@example.com"));
    assert_eq!(as_kept(good).principal.as_deref(), Some("you@example.com"));

    let mut linked = claimed.clone();
    linked.credential = RecordId::parse(CREDENTIAL);
    assert_eq!(as_kept(linked).principal.as_deref(), Some(sentence));
    let mut used = claimed;
    used.last_used = Some(1);
    assert_eq!(as_kept(used).principal.as_deref(), Some(sentence));

    let token = record(Method::PastedToken, Some("you@example.com"));
    assert_eq!(as_kept(token).principal, None, "never learned");
}

/// A name with a character that draws nothing is no resource's, wherever that stands: it would look
/// like another's. It is shown with a visible mark in its place, so that the two are told apart; a
/// name that one can have is shown as it is (SEC-128, LOC-045).
#[test]
fn a_name_that_would_look_like_another_is_no_resources_and_shows_why() {
    covers!("SEC-128", "LOC-045", "SEC-110");
    for blank in [
        '\u{3164}',
        '\u{2800}',
        '\u{1CBB}',
        '\u{FFA0}',
        '\u{34F}',
        '\u{FE0F}',
        '\u{17B4}',
        '\u{180B}',
        '\u{E0100}',
    ] {
        for (name, shown) in [
            (format!("shop{blank}"), "shop□"),
            (format!("sh{blank}op"), "sh□op"),
            (format!("{blank}shop"), "□shop"),
        ] {
            assert!(!is_resource_name(&name), "{name:?}");
            assert_eq!(resource_shown(&name), shown, "{name:?}");
        }
    }
    for good in ["shop", "shop□", "vie\u{323}\u{302}t"] {
        assert!(is_resource_name(good), "{good:?}");
        assert_eq!(resource_shown(good), good);
    }
}

/// A resource's name that no resource can have is left out of what a stored record gives access to,
/// and its read-only mark stays: a request can still carry the name (SEC-128, SEC-110).
#[test]
fn a_stored_resource_that_no_name_fits_is_left_out_but_for_its_mark() {
    covers!("SEC-128", "SEC-110");
    assert!(is_resource_name("(default)") && is_resource_name(&"a".repeat(253)));
    for bad in ["", "two words", "a\u{200b}", &"a".repeat(254)] {
        assert!(!is_resource_name(bad), "{bad:?}");
    }
    let resource = |name: &str| Resource {
        kind: ResourceKind::Bucket,
        name: name.to_owned(),
    };
    let entry = |name: &str| ResourceSetEntry {
        kind: ResourceSetKind::Bucket,
        name: name.to_owned(),
        mark: ResourceMark::FromFile,
    };
    let mut read = record(Method::Gcloud, None);
    read.added_resources = vec![resource("good"), resource(HOSTILE)];
    read.read_only_resources = vec![resource(HOSTILE), resource("good")];
    read.resource_set = vec![entry(HOSTILE), entry("good")];
    let read = as_kept(read);
    assert_eq!(read.added_resources, [resource("good")]);
    assert_eq!(
        read.read_only_resources,
        [resource(HOSTILE), resource("good")]
    );
    assert_eq!(read.resource_set, [entry("good")]);
}

proptest! {
    #![proptest_config(config(256))]

    /// No character of a kept text has more than eight marks, whatever stands between them, and the
    /// text stays as it is (SEC-128).
    #[test]
    fn a_kept_text_has_no_run_of_marks(
        raw in prop::collection::vec(
            prop::sample::select(vec![
                '\u{301}', '\u{301}', '\u{301}', '\u{5B8}', '\u{34F}', '\u{FE0F}', '\u{E0100}',
                '\u{E33}', '\u{1161}', '\u{1160}', '\u{1100}', '\u{1100}', '\u{115F}',
                'a', ' ', '\n', '\u{3164}', '□',
            ]),
            0..300,
        ),
    ) {
        covers!(P: "SEC-128");
        let once = kept(&String::from_iter(raw));
        let marks = [
            '\u{301}', '\u{5B8}', '\u{34F}', '\u{FE0F}', '\u{E0100}', '\u{E33}', '\u{1161}',
        ];
        prop_assert!(!once.contains(&"\u{1100}".repeat(10)), "{once:?}");
        for run in once.split(|c| !marks.contains(&c)) {
            prop_assert!(run.chars().count() <= 8, "{once:?}");
        }
        prop_assert_eq!(&kept(&once), &once);
        if !once.trim().is_empty() {
            prop_assert!(typed(once, text!("name")).is_ok());
        }
    }

    /// Whatever a text holds, its kept form has no character that hides, is no longer than 200
    /// characters and an ellipsis, and can be given back as typed unless it is blank (SEC-128).
    #[test]
    fn a_kept_text_is_bounded_plain_and_stays_as_it_is(raw in hostile_text(400)) {
        covers!(P: "SEC-128");
        let once = kept(&raw);
        prop_assert!(!once.contains(firecraft_model::must_escape));
        prop_assert!(once.chars().count() <= 201);
        prop_assert_eq!(&kept(&once), &once);
        if !once.trim().is_empty() {
            prop_assert!(typed(once, text!("name")).is_ok());
        }
    }
}
