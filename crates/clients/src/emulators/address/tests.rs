use std::net::{Ipv4Addr, Ipv6Addr};

use super::{AddedHosts, EmulatorAddress, EmulatorHost, Scheme, usable_address, usable_host};
use crate::emulators::EmulatorService;
use firecraft_model::{Error, FactValue};
use firecraft_ports::PlatformKind::{Desktop, Web};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

fn column(error: &Error) -> u64 {
    match error.fact("column") {
        Some(FactValue::Unsigned(column)) => column,
        other => panic!("no column: {other:?}"),
    }
}

#[test]
fn a_host_name_an_ipv4_address_or_an_ipv6_address_in_brackets_is_accepted() {
    covers!("CON-121", "CON-122");
    let cases = [
        (
            "127.0.0.1:8080",
            Scheme::Http,
            EmulatorHost::Ipv4(Ipv4Addr::LOCALHOST),
            8080,
        ),
        (
            "http://127.0.0.1:8080/",
            Scheme::Http,
            EmulatorHost::Ipv4(Ipv4Addr::LOCALHOST),
            8080,
        ),
        (
            "HTTP://localhost:9099",
            Scheme::Http,
            EmulatorHost::Name("localhost".into()),
            9099,
        ),
        (
            "[::1]:9000",
            Scheme::Http,
            EmulatorHost::Ipv6(Ipv6Addr::LOCALHOST),
            9000,
        ),
        (
            "https://Emulators.Example.test:443",
            Scheme::Https,
            EmulatorHost::Name("emulators.example.test".into()),
            443,
        ),
        (
            "192.0.2.10:9199",
            Scheme::Http,
            EmulatorHost::Ipv4(Ipv4Addr::new(192, 0, 2, 10)),
            9199,
        ),
        (
            "http://[2001:db8::5]:65535",
            Scheme::Http,
            EmulatorHost::Ipv6("2001:db8::5".parse().unwrap()),
            65535,
        ),
        (
            "emulator-host:1",
            Scheme::Http,
            EmulatorHost::Name("emulator-host".into()),
            1,
        ),
    ];
    for (text, scheme, host, port) in cases {
        let address = EmulatorAddress::parse(text, Desktop).unwrap();
        assert_eq!(address.scheme(), scheme, "{text}");
        assert_eq!(address.host(), &host, "{text}");
        assert_eq!(address.port(), port, "{text}");
        assert_eq!(address.needs_warning(), !host.is_loopback(), "{text}");
    }
}

#[test]
fn every_refusal_names_its_reason_and_column_and_nothing_of_the_text() {
    covers!("CON-121", "CON-122", "SEC-041");
    let cases = [
        ("", Desktop, "clients.emulator_address_empty", 1),
        (
            "ftp://127.0.0.1:21",
            Desktop,
            "clients.emulator_address_scheme",
            1,
        ),
        ("127.0.0.1", Desktop, "clients.emulator_address_port", 10),
        ("127.0.0.1:", Desktop, "clients.emulator_address_port", 11),
        ("127.0.0.1:0", Desktop, "clients.emulator_address_port", 11),
        (
            "127.0.0.1:65536",
            Desktop,
            "clients.emulator_address_port",
            11,
        ),
        (
            "127.0.0.1:08080",
            Desktop,
            "clients.emulator_address_port",
            11,
        ),
        (
            "127.0.0.1:8080/x",
            Desktop,
            "clients.emulator_address_trailing",
            16,
        ),
        (
            "127.0.0.1:8080?ns=x",
            Desktop,
            "clients.emulator_address_trailing",
            15,
        ),
        (
            "::1:8080",
            Desktop,
            "clients.emulator_address_ipv6_brackets",
            1,
        ),
        ("[::1:8080", Desktop, "clients.emulator_address_host", 1),
        ("[not-v6]:8080", Desktop, "clients.emulator_address_host", 2),
        (
            "user@127.0.0.1:8080",
            Desktop,
            "clients.emulator_address_host",
            5,
        ),
        (
            "exa mple.test:8080",
            Desktop,
            "clients.emulator_address_host",
            4,
        ),
        ("-x.test:8080", Desktop, "clients.emulator_address_host", 1),
        ("127.1:8080", Desktop, "clients.emulator_address_host", 1),
        ("host.123:8080", Desktop, "clients.emulator_address_host", 1),
        ("a..test:8080", Desktop, "clients.emulator_address_host", 3),
        (
            "https://127.0.0.1:8080",
            Web,
            "clients.emulator_address_https_desktop_only",
            1,
        ),
        (
            "192.0.2.10:8080",
            Web,
            "clients.emulator_address_remote_desktop_only",
            1,
        ),
        (
            "http://host.test:8080",
            Web,
            "clients.emulator_address_remote_desktop_only",
            8,
        ),
    ];
    for (text, platform, code, at) in cases {
        let error = EmulatorAddress::parse(text, platform).unwrap_err();
        assert_eq!(
            (error.code().as_str(), column(&error)),
            (code, at),
            "{text:?}"
        );
        let shown = format!("{error:?}");
        for part in ["example", "host.test", "192.0", "user", "ftp"] {
            assert!(!shown.contains(part), "{shown}");
        }
    }
    // On the web, loopback over HTTP is the one kind of address (CON-035).
    assert!(EmulatorAddress::parse("http://127.0.0.1:8080", Web).is_ok());
    assert!(EmulatorAddress::parse("[::1]:8080", Web).is_ok());
    assert!(EmulatorAddress::parse("localhost:8080", Web).is_ok());
}

#[test]
fn the_prefilled_address_of_each_service_is_loopback_at_its_default_port() {
    covers!("CON-118");
    for service in EmulatorService::ALL {
        let address = EmulatorAddress::default_for(service);
        assert_eq!(address.port(), service.default_port());
        assert!(address.host().is_loopback() && !address.needs_warning());
        assert_eq!(address.scheme(), Scheme::Http);
        assert_eq!(
            address.url("/").unwrap().as_str(),
            format!("http://127.0.0.1:{}/", service.default_port())
        );
    }
}

#[test]
fn a_host_from_an_answer_is_used_only_when_it_is_loopback_or_added() {
    covers!("CON-117", "CON-030", "SEC-022", "SEC-054");
    let none = AddedHosts::none();
    for (text, used) in [
        ("127.0.0.1", "127.0.0.1"),
        ("::1", "[::1]"),
        ("[::1]", "[::1]"),
        ("localhost", "localhost"),
        ("LOCALHOST", "localhost"),
        // The wildcard addresses, as the hub would write them if it did not rewrite them
        // (KC-308): their loopback address.
        ("0.0.0.0", "127.0.0.1"),
        ("::", "[::1]"),
        ("[::]", "[::1]"),
    ] {
        let host = usable_host(text, 8080, &none).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(host.url_text(), used, "{text}");
    }
    for text in [
        "127.0.0.2",
        "192.0.2.10",
        "::ffff:127.0.0.1",
        "localhost.",
        "emulators.example.test",
        "127.0.0.1:8080",
        "http://127.0.0.1",
        "",
        "[::1",
        "evil.test/127.0.0.1",
        "127.0.0.1@evil.test",
    ] {
        assert_eq!(usable_host(text, 8080, &none), None, "{text}");
    }
    // A host the user added, for that port only.
    let added = AddedHosts::new(vec![
        EmulatorAddress::http(EmulatorHost::Name("emulators.example.test".into()), 8080),
        EmulatorAddress::http(EmulatorHost::Ipv4(Ipv4Addr::new(192, 0, 2, 10)), 9099),
    ]);
    assert!(usable_host("Emulators.Example.test", 8080, &added).is_some());
    assert!(usable_host("emulators.example.test", 9099, &added).is_none());
    assert!(usable_host("192.0.2.10", 9099, &added).is_some());
    assert!(usable_host("192.0.2.11", 9099, &added).is_none());
    assert_eq!(format!("{added:?}"), "AddedHosts(<2>)");
}

#[test]
fn a_host_shows_only_whether_it_is_loopback() {
    covers!("SEC-041");
    let host = EmulatorHost::parse("emulators.example.test").unwrap();
    assert_eq!(format!("{host:?}"), "EmulatorHost(<other>)");
    let address = EmulatorAddress::http(host, 8080);
    assert!(!format!("{address:?}").contains("example"));
    assert_eq!(
        format!("{:?}", EmulatorHost::LOOPBACK_V4),
        "EmulatorHost(loopback)"
    );
    assert!(EmulatorHost::parse("emulators example").is_err());
}

/// The text of an address made of generated parts.
fn written(scheme: Option<&str>, host: &str, port: u16, slash: bool) -> String {
    format!(
        "{}{host}:{port}{}",
        scheme.map(|s| format!("{s}://")).unwrap_or_default(),
        if slash { "/" } else { "" }
    )
}

fn host_text() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<[u8; 4]>().prop_map(|b| Ipv4Addr::from(b).to_string()),
        any::<[u16; 8]>().prop_map(|s| format!("[{}]", Ipv6Addr::from(s))),
        "[a-z][a-z0-9]{0,10}(-[a-z0-9]{1,5})?(\\.[a-z][a-z0-9]{0,8}){0,3}",
        Just(String::from("localhost")),
    ]
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn any_text_gives_an_address_or_a_located_refusal_that_shows_none_of_it(
        text in hostile_text(40),
    ) {
        covers!(P: "ARC-004", "CON-121", "QA-061");
        for platform in [Desktop, Web] {
            match EmulatorAddress::parse(&text, platform) {
                Ok(address) => {
                    prop_assert!(address.port() != 0);
                    prop_assert!(platform == Desktop || address.host().is_loopback());
                    prop_assert!(platform == Desktop || address.scheme() == Scheme::Http);
                }
                Err(error) => {
                    let at = column(&error);
                    let length = u64::try_from(text.chars().count()).unwrap();
                    prop_assert!((1..=length.saturating_add(1)).contains(&at), "{} of {}", at, length);
                    prop_assert!(error.code().as_str().starts_with("clients.emulator_address_"));
                    // Only the code and the column: no text of the input.
                    prop_assert_eq!(error.facts().len(), 1);
                }
            }
        }
    }

    #[test]
    fn every_written_address_is_read_back(
        scheme in prop::option::of(prop_oneof![Just("http"), Just("https"), Just("HTTP")]),
        host in host_text(),
        port in 1_u16..,
        slash in any::<bool>(),
    ) {
        covers!(P: "ARC-004", "CON-121", "QA-061");
        let text = written(scheme, &host, port, slash);
        let address = EmulatorAddress::parse(&text, Desktop).unwrap();
        prop_assert_eq!(address.port(), port);
        let expected_host = EmulatorHost::parse(&host).unwrap();
        prop_assert_eq!(address.host(), &expected_host);
        let url = address.url("/").unwrap();
        prop_assert_eq!(url.port_or_known_default(), Some(port));
        let reached = EmulatorHost::parse(url.host_str().unwrap()).unwrap();
        prop_assert_eq!(reached, expected_host);
    }
}

#[test]
fn an_added_host_is_used_with_the_scheme_the_user_chose() {
    covers!("CON-122", "CON-030", "SEC-021");
    let tls = EmulatorAddress::new(
        Scheme::Https,
        EmulatorHost::Name("tls.example.test".into()),
        8443,
    );
    let added = AddedHosts::new(vec![tls.clone()]);
    // A host added as `https` is used as `https`, whatever an answer or a file says.
    assert_eq!(usable_address("tls.example.test", 8443, &added), Some(tls));
    assert_eq!(usable_address("tls.example.test", 8080, &added), None);
    // Loopback that the user did not add stays `http`.
    let loopback = usable_address("127.0.0.1", 8080, &added).unwrap();
    assert_eq!(loopback.scheme(), Scheme::Http);
    assert_eq!(
        loopback.root_url().unwrap().as_str(),
        "http://127.0.0.1:8080/"
    );
    // Loopback the user added behind a TLS proxy keeps that scheme.
    let proxied = EmulatorAddress::new(Scheme::Https, EmulatorHost::LOOPBACK_V4, 9443);
    let added = AddedHosts::new(vec![proxied.clone()]);
    assert_eq!(usable_address("127.0.0.1", 9443, &added), Some(proxied));
}
