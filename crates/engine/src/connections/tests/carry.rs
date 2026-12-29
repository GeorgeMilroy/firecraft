//! What the session holds is carried over when the store of the same tab is opened anew (ARC-045):
//! only where the lock is granted, and only to connections that are what they were.

use firecraft_store::keeping::families_for;
use firecraft_store::records::{Connections, Credentials, EmulatorHost, ProjectNumber};
use firecraft_store::{RecordKey, Store};

use super::*;
use crate::StoreState;
use crate::store_tests::Tab;

const SESSION: Made = Made {
    home: CredentialHome::Session,
    network: true,
    network_failed: false,
};

/// The store of `source` as another tab opens it, which raises the epoch.
fn another_tab(source: &Source, home: CredentialHome) -> Store {
    let ports = firecraft_store::Ports {
        kv: Arc::new(source.kv.clone()),
        keys: Arc::new(source.keys.clone()),
        random: Arc::new(FakeRandom::with_seed(29)),
        clock: Arc::new(FakeClock::default()),
    };
    block_on(Store::open(ports, families_for(home), Fencing::Epoch))
        .unwrap()
        .unwrap()
}

/// Another tab changes each connection with `change`, or removes it where that says so.
fn changed_elsewhere(source: &Source, change: impl Fn(&mut ConnectionRecord) -> bool) {
    let mut store = another_tab(source, CredentialHome::Session);
    let listing = block_on(store.list::<Connections>()).unwrap().unwrap();
    for listed in listing.records {
        let mut record = listed.record;
        let key = record.id.record_key();
        if change(&mut record) {
            block_on(store.put::<Connections>(key, record))
                .unwrap()
                .unwrap();
        } else {
            block_on(store.delete::<Connections>(key)).unwrap().unwrap();
        }
    }
}

/// The epoch refuses a change of this tab, which still holds the lock.
fn is_refused(rig: &Rig) {
    let dark = json!({"key": "appearance.theme", "value": "dark"});
    assert_eq!(code(rig.run("settings.set", &dark)), "store.epoch.lost");
}

/// A tab with a key, a second connection that shares it, and a pasted token.
fn session() -> Rig {
    let google = Google::knowing(&["demo-project", "demo-other"]);
    with_session(rig_with(&new_source(), &google, &SESSION))
}

fn with_session(rig: Rig) -> Rig {
    let key = id_of(&rig.add_key(&json!({ "name": "Key" })));
    let shares = json!({
        "from": key, "project_id": "demo-other", "environment": "development", "name": "Shares",
    });
    rig.run("connections.add_project", &shares).unwrap();
    rig.add_token(&json!({ "name": "Token", "label": "me" }));
    assert_eq!(states(&rig), ["ready"; 3]);
    rig
}

fn states(rig: &Rig) -> Vec<String> {
    let state = |connection: &Value| connection["state"]["state"].as_str().unwrap().to_owned();
    rig.list().iter().map(state).collect()
}

/// The credentials of the session and a pasted token outlast the reopening, however often it
/// happens, and work after it.
#[test]
fn the_session_goes_on_when_its_store_is_opened_anew() {
    covers!("ARC-045", "SEC-076", "CON-026");
    let rig = session();
    for _ in 0..3 {
        drop(another_tab(&rig.source, SESSION.home));
        is_refused(&rig);
        assert_eq!(states(&rig), ["ready"; 3]);
    }
    assert_eq!(rig.signer.releases(), 0);
    let signed = rig.google.token_requests().len();
    for connection in rig.list() {
        let id = &connection["id"];
        rig.run("connections.test", &json!({ "connection": id }))
            .unwrap();
    }
    assert!(rig.google.token_requests().len() > signed, "the key signs");
    let last = rig.google.received().last().cloned().unwrap();
    assert_eq!(last.authorization, Some(format!("Bearer {PASTED}")));

    // The key goes with the last connection that uses it, as before.
    for name in ["Key", "Shares"] {
        assert_eq!(rig.signer.releases(), 0);
        let listed = rig.list();
        let one = listed.iter().find(|one| one["name"] == name).unwrap();
        rig.confirmed(
            "connections.remove",
            &json!({ "connection": one["id"] }),
            name,
        )
        .unwrap();
    }
    assert_eq!(rig.signer.releases(), 1);
}

/// An opening that fails while the tab holds the lock ends nothing: the next one brings the session
/// back.
#[test]
fn a_reopening_that_fails_keeps_the_session_for_the_next() {
    covers!("ARC-045");
    let rig = session();
    drop(another_tab(&rig.source, SESSION.home));
    is_refused(&rig);
    let failure = Error::new(
        Category::Internal,
        firecraft_model::error_code!("fake.scan"),
    );
    rig.source
        .kv
        .faults()
        .fail_next(firecraft_ports::fakes::FakeKvStore::SCAN, failure);
    let failed = block_on(rig.engine.open_store()).unwrap();
    assert!(matches!(failed, StoreState::Failed { .. }), "{failed:?}");
    assert_eq!(rig.signer.releases(), 0);
    let opened = block_on(rig.engine.open_store()).unwrap();
    assert!(opened.is_open());
    assert_eq!(states(&rig), ["ready"; 3]);
}

/// Where the lock is not granted the session's credentials go at once, and do not come back, whatever
/// asked for the store.
#[test]
fn a_session_without_the_lock_ends() {
    covers!("ARC-045", "SEC-076");
    for case in ["opened", "erased", "not told"] {
        let source = new_source();
        let tab = Tab::new(&source);
        tab.unaware.store(true, Ordering::SeqCst);
        let google = Google::knowing(&["demo-project", "demo-other"]);
        let adapters = Arc::new(tab.clone());
        let rig = with_session(rig_through(&source, adapters, &google, &SESSION));
        if case != "not told" {
            tab.is_taken();
        }
        drop(another_tab(&source, SESSION.home));
        is_refused(&rig);
        match case {
            "opened" => {
                let state = block_on(rig.engine.open_store());
                assert_eq!(state, Some(StoreState::HeldElsewhere));
            }
            "erased" => {
                let erased = rig.confirmed("data.erase_all", &json!({}), "erase");
                assert_eq!(code(erased), "store.unavailable");
            }
            _ => {
                let failure = firecraft_model::error_code!("fake.lock");
                source.lock.faults().fail_next(
                    firecraft_ports::fakes::FakeInstanceLock::TRY_ACQUIRE,
                    Error::new(Category::Internal, failure),
                );
                let state = block_on(rig.engine.open_store()).unwrap();
                assert!(matches!(state, StoreState::Failed { .. }), "{state:?}");
            }
        }
        assert_eq!(rig.signer.releases(), 1, "{case}");
        tab.is_free();
        assert!(block_on(rig.engine.open_store()).unwrap().is_open());
        let reason = |connection: &Value| connection["state"]["reason"].clone();
        let reasons: Vec<Value> = rig.list().iter().map(reason).collect();
        let expected = ["session_ended", "session_ended", "paste_token"];
        assert_eq!(reasons, expected, "{case}");
    }
}

/// How another tab changes a connection.
type Change = fn(&mut ConnectionRecord) -> bool;

/// A connection that another tab made lead elsewhere, or to another account, gets nothing back; one
/// it only renamed does.
#[test]
fn a_connection_changed_elsewhere_gets_no_credential_back() {
    covers!("ARC-045", "SEC-076", "CON-101");
    let changes: [(&str, Change); 7] = [
        ("project", |record| {
            record.project_id = String::from("demo-third");
            true
        }),
        ("principal", |record| {
            record.principal = Some(String::from("other@example.com"));
            // A pasted token names no account (CON-029), so there is none to change.
            record.method != Kind::PastedToken
        }),
        ("label", |record| {
            record.principal_label = Some(String::from("other"));
            true
        }),
        ("method", |record| {
            record.method = match record.method {
                Kind::PastedToken => Kind::ServiceAccountKey,
                _ => Kind::PastedToken,
            };
            true
        }),
        ("credential", |record| {
            let other = RecordId::parse("11111111-0000-4000-8000-0000000000bb").unwrap();
            record.credential = Some(other);
            true
        }),
        ("emulators", |record| {
            record.emulators = vec![EmulatorHost {
                service: firecraft_store::records::EmulatorService::Firestore,
                host: String::from("127.0.0.1"),
                port: 8080,
                https: false,
            }];
            true
        }),
        ("removed", |_| false),
    ];
    for (case, change) in changes {
        let rig = session();
        changed_elsewhere(&rig.source, change);
        is_refused(&rig);
        let states = states(&rig);
        let ready = states.iter().any(|state| state == "ready");
        assert!(!ready, "{case}: {states:?}");
        assert_eq!(rig.signer.releases(), 1, "{case}");
    }

    // The one that is as it was keeps the key that another shared with it.
    let rig = session();
    changed_elsewhere(&rig.source, |record| {
        if record.name == "Shares" {
            record.project_id = String::from("demo-third");
        }
        true
    });
    is_refused(&rig);
    assert_eq!(states(&rig), ["ready", "credential_needed", "ready"]);

    // A name, and a project number read for the first time, change nothing; another number does.
    let rig = session();
    for (number, expected) in [("123", "ready"), ("124", "credential_needed")] {
        changed_elsewhere(&rig.source, |record| {
            record.name.push('!');
            record.project_number = ProjectNumber::parse(number);
            true
        });
        is_refused(&rig);
        assert_eq!(states(&rig), [expected; 3], "{number}");
    }
}

/// What another tab saved on the device under the same ID goes before the session's copy, so that
/// removing it later finds it.
#[test]
fn what_the_store_holds_goes_before_the_session() {
    covers!("ARC-045", "SEC-078");
    let made = Made {
        home: CredentialHome::Passphrase,
        ..SESSION
    };
    let google = Google::knowing(&["demo-project", "demo-other"]);
    let rig = with_session(rig_with(&new_source(), &google, &made));
    let mut store = another_tab(&rig.source, made.home);
    let listing = block_on(store.list::<Connections>()).unwrap().unwrap();
    let named = listing
        .records
        .into_iter()
        .find_map(|listed| listed.record.credential);
    let id = named.unwrap();
    let saved = CredentialRecord::GoogleSignIn(GoogleSignInRecord {
        id: id.clone(),
        client: id.clone(),
        client_id: String::new(),
        sub: String::from("1"),
        email: String::new(),
        scopes: Vec::new(),
        refresh_token: Secret::new(SecretBytes::new(b"synthetic".to_vec())),
    });
    let key: RecordKey = id.record_key();
    block_on(store.put::<Credentials>(key, saved))
        .unwrap()
        .unwrap();
    is_refused(&rig);
    // Not a key: only the record in the store says so.
    assert_eq!(states(&rig), ["unavailable", "unavailable", "ready"]);
    assert_eq!(rig.signer.releases(), 1);
}
