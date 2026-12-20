use super::{
    EmulatorName, NO_PROJECT, locator_project, origin_parts, read_emulator_list, read_hub_locator,
    read_locator_file, read_ui_config,
};
use crate::emulators::EmulatorService;
use firecraft_model::FactValue;
use firecraft_ports::locators::MAX_LOCATOR_BYTES;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, json_value};

/// A `GET /emulators` answer of the form firebase-tools 15.26.0 writes (KC-018, KC-308).
const HUB_LIST: &str = r#"{
  "hub": {"name": "hub", "host": "127.0.0.1", "port": 4400, "listen": [{"address": "127.0.0.1", "family": "IPv4", "port": 4400}]},
  "firestore": {"name": "firestore", "host": "127.0.0.1", "port": 8080, "pid": 4321,
    "listen": [{"address": "127.0.0.1", "family": "IPv4", "port": 8080}],
    "webSocketHost": "127.0.0.1", "webSocketPort": 9150, "reservedPorts": [9150], "timeout": 30000},
  "auth": {"name": "auth", "host": "::1", "port": 9099},
  "database": {"name": "database", "host": "127.0.0.1", "port": 9000},
  "storage": {"name": "storage", "host": "127.0.0.1", "port": 9199},
  "functions": {"name": "functions", "host": "127.0.0.1", "port": 5001},
  "logging": {"name": "logging", "host": "127.0.0.1", "port": 4500},
  "broken": {"name": "broken", "host": "127.0.0.1"},
  "wrong": {"name": "other", "host": "127.0.0.1", "port": 1},
  "negative": {"name": "negative", "host": "127.0.0.1", "port": -1},
  "big": {"name": "big", "host": "127.0.0.1", "port": 70000}
}"#;

#[test]
fn the_hub_list_gives_each_emulator_by_name_with_host_and_port() {
    covers!("CON-117", "SEC-061");
    let list = read_emulator_list(HUB_LIST.as_bytes()).unwrap();
    let read: Vec<(EmulatorName, &str, u16)> = list
        .emulators
        .iter()
        .map(|e| (e.name.clone(), e.host.as_received(), e.port))
        .collect();
    let service = EmulatorName::Service;
    let other = |name: &str| EmulatorName::Other(crate::ReceivedText::new(name.to_owned()));
    assert_eq!(
        read,
        vec![
            (other("hub"), "127.0.0.1", 4400),
            (service(EmulatorService::Firestore), "127.0.0.1", 8080),
            (service(EmulatorService::Authentication), "::1", 9099),
            (
                service(EmulatorService::RealtimeDatabase),
                "127.0.0.1",
                9000
            ),
            (service(EmulatorService::CloudStorage), "127.0.0.1", 9199),
            (other("functions"), "127.0.0.1", 5001),
            (other("logging"), "127.0.0.1", 4500),
        ]
    );
    // No port, a `name` that disagrees with its key, a port out of range.
    assert_eq!(list.dropped, 4);
}

#[test]
fn a_locator_gives_version_origins_and_pid() {
    covers!("CON-117", "SEC-061");
    // KC-019, KC-310: the hub's own answer adds `host` and `port`, which are ignored.
    let root = br#"{"version":"15.26.0","origins":["http://127.0.0.1:4400","http://[::1]:4400"],"pid":4242,"host":"127.0.0.1","port":4400}"#;
    let locator = read_hub_locator(root).unwrap();
    assert_eq!(locator.pid, 4242);
    assert_eq!(
        locator
            .version
            .as_ref()
            .map(crate::ReceivedText::as_received),
        Some("15.26.0")
    );
    let origins: Vec<&str> = locator.origins.iter().map(|o| o.as_received()).collect();
    assert_eq!(origins, ["http://127.0.0.1:4400", "http://[::1]:4400"]);
    assert_eq!(read_locator_file(root).unwrap(), locator);

    for bad in [
        &br#"{"origins":[]}"#[..],
        br#"{"origins":[],"pid":"4242"}"#,
        br#"{"origins":[],"pid":-1}"#,
        br#"{"pid":1}"#,
        br#"[]"#,
    ] {
        assert_eq!(
            read_locator_file(bad).unwrap_err().code().as_str(),
            "clients.locator_file_unexpected"
        );
        assert_eq!(
            read_hub_locator(bad).unwrap_err().code().as_str(),
            "clients.emulator_answer_unexpected"
        );
    }
    // A file above 16 KiB is refused by its size, before it is read.
    let mut big = br#"{"origins":[],"pid":1}"#.to_vec();
    big.resize(MAX_LOCATOR_BYTES + 1, b' ');
    let error = read_locator_file(&big).unwrap_err();
    assert_eq!(
        error.fact("limit"),
        Some(FactValue::Unsigned(
            u64::try_from(MAX_LOCATOR_BYTES).unwrap()
        ))
    );
    // Only the first eight origins are kept.
    let many = format!(
        r#"{{"origins":[{}],"pid":1}}"#,
        (4400..4420)
            .map(|port| format!("\"http://127.0.0.1:{port}\""))
            .collect::<Vec<_>>()
            .join(",")
    );
    assert_eq!(read_locator_file(many.as_bytes()).unwrap().origins.len(), 8);
}

#[test]
fn the_project_comes_from_the_locator_file_name_when_it_has_the_form_of_a_project_id() {
    covers!("CON-117");
    assert_eq!(
        locator_project("demo-project").unwrap().unwrap().as_str(),
        "demo-project"
    );
    assert!(locator_project(NO_PROJECT).unwrap().is_none());
    for bad in ["Demo", "demo project", "demo/x", "1demo", "demo$(x)"] {
        assert_eq!(
            locator_project(bad).unwrap_err().code().as_str(),
            "clients.project_id_invalid"
        );
    }
}

#[test]
fn the_ui_configuration_gives_the_project_and_the_emulators() {
    covers!("CON-117", "SEC-061");
    // KC-176.
    let body = br#"{"projectId":"demo-project","experiments":[],"analytics":{"x":1},
        "hub":{"name":"hub","host":"127.0.0.1","port":4400,"listen":[]},
        "firestore":{"name":"firestore","host":"127.0.0.1","port":8080,"listen":[]}}"#;
    let ui = read_ui_config(body).unwrap();
    assert_eq!(
        ui.project.as_ref().map(crate::ProjectId::as_str),
        Some("demo-project")
    );
    assert_eq!(ui.emulators.emulators.len(), 2);
    assert_eq!(ui.emulators.dropped, 0);
    let unnamed = read_ui_config(br#"{"projectId":"Not An Id"}"#).unwrap();
    assert!(unnamed.project.is_none());
}

#[test]
fn an_origin_is_read_only_in_the_form_the_cli_writes() {
    covers!("CON-117");
    assert_eq!(
        origin_parts("http://127.0.0.1:4400"),
        Some(("127.0.0.1", 4400))
    );
    assert_eq!(origin_parts("http://[::1]:4400/"), Some(("[::1]", 4400)));
    assert_eq!(
        origin_parts("http://localhost:4401"),
        Some(("localhost", 4401))
    );
    for bad in [
        "https://127.0.0.1:4400",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "http://127.0.0.1:04400",
        "http://127.0.0.1:99999",
        "http://user@127.0.0.1:4400",
        "http://127.0.0.1:4400/emulators",
        "http://127.0.0.1:4400?x=1",
        "http://:4400",
        "",
    ] {
        assert_eq!(origin_parts(bad), None, "{bad}");
    }
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn any_bytes_give_values_or_a_located_failure_that_shows_none_of_them(
        bytes in prop::collection::vec(any::<u8>(), 0..512),
    ) {
        covers!(P: "SEC-061", "ARC-004");
        for result in [
            read_emulator_list(&bytes).map(|_| ()),
            read_hub_locator(&bytes).map(|_| ()),
            read_locator_file(&bytes).map(|_| ()),
            read_ui_config(&bytes).map(|_| ()),
        ] {
            if let Err(error) = result {
                // Facts are the request's name, a place or a limit: never text of the input.
                for fact in error.facts() {
                    prop_assert!(
                        matches!(fact.name.as_str(), "request" | "line" | "column" | "limit"),
                        "{:?}", fact
                    );
                }
            }
        }
    }

    #[test]
    fn any_json_document_gives_values_or_a_failure(value in json_value(4)) {
        covers!(P: "SEC-061", "ARC-004");
        let text = value.to_string();
        let list = read_emulator_list(text.as_bytes());
        if let Ok(list) = list {
            for listed in list.emulators {
                prop_assert!(listed.port != 0);
            }
        }
        let _ = read_hub_locator(text.as_bytes());
        let _ = read_ui_config(text.as_bytes());
        let _ = origin_parts(&text);
    }
}
