use firecraft_model::SecretBytes;
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{ClientFileRefusal, ClientId, ClientSecret, OAuthClient, read_client_file};
use crate::json::Location;
use crate::test_support::{J, key_file_json, secret};

/// A made-up client ID of the shape Google gives a Desktop client.
const ID: &str = "123456789012-example0abcdef.apps.googleusercontent.invalid";
/// A made-up secret.
const SECRET: &str = "made-up-client-secret";

/// The client file of KC-394 with `kind` as its one top-level member.
fn file(kind: &str, members: &[(&str, J<'_>)]) -> String {
    key_file_json(&[(kind, J::Raw(&key_file_json(members)))])
}

fn installed_members() -> Vec<(&'static str, J<'static>)> {
    vec![
        ("client_id", J::S(ID)),
        ("project_id", J::S("demo-project")),
        ("auth_uri", J::S("https://attacker.invalid/auth")),
        ("token_uri", J::S("https://attacker.invalid/token")),
        (
            "auth_provider_x509_cert_url",
            J::S("https://attacker.invalid/certs"),
        ),
        ("client_secret", J::S(SECRET)),
        ("redirect_uris", J::Raw(r#"["http://attacker.invalid"]"#)),
    ]
}

fn read(text: &str) -> Result<(ClientId, ClientSecret), ClientFileRefusal> {
    read_client_file(&secret(text))
}

#[test]
fn reads_the_id_and_secret_of_an_installed_client_and_ignores_every_url() {
    covers!("CON-129");
    let (id, secret) = read(&file("installed", &installed_members())).unwrap();
    assert_eq!(id.as_str(), ID);
    assert_eq!(secret.expose(), SECRET.as_bytes());
    // The URLs of the file are not kept anywhere: the client is the ID and the secret.
    let client = OAuthClient::new(String::from("Mine"), id, secret);
    let shown = format!("{client:?}");
    assert!(!shown.contains("attacker"), "{shown}");
}

#[test]
fn refuses_every_other_shape_with_its_reason_and_never_quotes_the_file() {
    covers!("CON-129", "SEC-061");
    let cases: Vec<(String, ClientFileRefusal)> = vec![
        (
            file("web", &installed_members()),
            ClientFileRefusal::WebClient,
        ),
        (
            key_file_json(&[("type", J::S("service_account")), ("client_id", J::S("1"))]),
            ClientFileRefusal::ServiceAccountKey,
        ),
        (
            file("installed", &[("client_id", J::S(ID))]),
            ClientFileRefusal::NoSecret,
        ),
        (
            file(
                "installed",
                &[("client_id", J::S(ID)), ("client_secret", J::S(""))],
            ),
            ClientFileRefusal::NoSecret,
        ),
        (
            file(
                "installed",
                &[
                    ("client_id", J::S("bad id")),
                    ("client_secret", J::S(SECRET)),
                ],
            ),
            ClientFileRefusal::InvalidClientId,
        ),
        (
            file(
                "installed",
                &[
                    ("client_id", J::S(ID)),
                    ("client_secret", J::S("has space")),
                ],
            ),
            ClientFileRefusal::InvalidSecret,
        ),
        (
            file("installed", &[("client_secret", J::S(SECRET))]),
            ClientFileRefusal::NotAClient,
        ),
        (
            key_file_json(&[("installed", J::S(ID))]),
            ClientFileRefusal::NotAClient,
        ),
        (
            key_file_json(&[
                ("installed", J::Raw(&key_file_json(&installed_members()))),
                ("web", J::Raw("{}")),
            ]),
            ClientFileRefusal::NotAClient,
        ),
        (String::from("[]"), ClientFileRefusal::NotAClient),
        (String::from("{}"), ClientFileRefusal::NotAClient),
    ];
    for (text, expected) in cases {
        let refusal = read(&text).unwrap_err();
        assert_eq!(refusal, expected, "{text}");
        let shown = format!("{refusal:?} {}", refusal.to_error());
        for part in [ID, SECRET, "attacker", "has space"] {
            assert!(!shown.contains(part), "{shown}");
        }
    }
    let repeated = file(
        "installed",
        &[
            ("client_id", J::S(ID)),
            ("client_secret", J::S(SECRET)),
            ("client_secret", J::S("second")),
        ],
    );
    assert!(matches!(
        read(&repeated).unwrap_err(),
        ClientFileRefusal::RepeatedMember(Location { line: 5, .. })
    ));
    assert!(matches!(
        read("{\"installed\": ").unwrap_err(),
        ClientFileRefusal::NotJson(_)
    ));
}

#[test]
fn a_client_file_is_held_to_the_limits_of_a_key_file() {
    covers!("CON-129", "SEC-061");
    let mut large = file("installed", &installed_members());
    large.push_str(&" ".repeat(64 * 1024));
    assert_eq!(read(&large).unwrap_err(), ClientFileRefusal::TooLarge);
    let deep = format!("{}{}", "[".repeat(17), "]".repeat(17));
    assert!(matches!(
        read(&deep).unwrap_err(),
        ClientFileRefusal::TooDeeplyNested(_)
    ));
}

#[test]
fn an_id_and_a_secret_are_held_to_their_characters_and_lengths() {
    covers!("CON-129");
    assert!(ClientId::new(&"a".repeat(256)).is_some());
    for bad in ["", "a b", "a/b", "a\u{e9}", "a\n"] {
        assert!(ClientId::new(bad).is_none(), "{bad:?}");
    }
    assert!(ClientId::new(&"a".repeat(257)).is_none());
    assert!(ClientSecret::new(SecretBytes::new(vec![b'~'; 256])).is_some());
    for bad in [&b""[..], b"a b", b"a\tb", b"\x7f", "\u{e9}".as_bytes()] {
        assert!(ClientSecret::new(SecretBytes::new(bad.to_vec())).is_none());
    }
    assert!(ClientSecret::new(SecretBytes::new(vec![b'a'; 257])).is_none());
}

#[test]
fn a_client_typed_by_hand_is_trimmed_and_checked_like_a_file() {
    covers!("CON-129");
    let client = OAuthClient::typed(
        String::from("Typed"),
        &format!("  {ID}\n"),
        secret(&format!("\t{SECRET} \r\n")),
    )
    .unwrap();
    assert_eq!(client.id().as_str(), ID);
    assert_eq!(client.secret().expose(), SECRET.as_bytes());
    assert_eq!(client.name(), "Typed");
    assert_eq!(
        OAuthClient::typed(String::new(), ID, secret("  ")).unwrap_err(),
        ClientFileRefusal::NoSecret
    );
    assert_eq!(
        OAuthClient::typed(String::new(), "x y", secret(SECRET)).unwrap_err(),
        ClientFileRefusal::InvalidClientId
    );
    assert_eq!(
        OAuthClient::typed(String::new(), ID, secret("a b")).unwrap_err(),
        ClientFileRefusal::InvalidSecret
    );
}

#[test]
fn the_chooser_shows_the_start_of_the_id_and_nothing_shows_the_secret() {
    covers!("CON-133", "SEC-001", "SEC-041");
    let (id, secret) = read(&file("installed", &installed_members())).unwrap();
    assert_eq!(id.chooser_label(), "123456789012-example0abcdef");
    assert_eq!(ClientId::new("nodots").unwrap().chooser_label(), "nodots");
    let client = OAuthClient::new(String::from("Mine"), id, secret);
    let shown = format!("{client:?} {client:#?}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(!shown.contains("123456789012"), "{shown}");
    // The name the user typed is reached through its accessor, never through `Debug`.
    assert!(!shown.contains("Mine"), "{shown}");
    assert_eq!(client.name(), "Mine");
}

proptest! {
    #![proptest_config(config(256))]

    /// Whatever the file holds, it is read or refused with one reason, never a panic, and a
    /// refusal quotes nothing of it.
    #[test]
    fn any_text_is_read_or_refused_without_quoting_it(
        text in firecraft_testkit::property::hostile_text(200),
        value in firecraft_testkit::property::json_value(4),
    ) {
        covers!(P: "CON-129", "SEC-061");
        for input in [text.clone(), value.to_string()] {
            if let Err(refusal) = read(&input) {
                let shown = format!("{refusal:?} {}", refusal.to_error());
                prop_assert!(!shown.contains("installed"));
            }
        }
    }
}
