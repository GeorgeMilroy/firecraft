//! Keeping connections and credentials: where a credential goes on each platform (SEC-001,
//! SEC-076), saving and removing in one batch (CON-054, SEC-007), and the Google sign-in that
//! outlives its connections (CON-132).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts here are small and fixed by the test"
)]

use firecraft_testkit::covers;

use super::{
    CREDENTIAL_MISMATCH, CredentialHome, Keeper, NO_SUCH_CONNECTION, Removal,
    SESSION_STORE_HOLDS_CREDENTIALS, families_for,
};
use crate::errors::{FAMILY_UNKNOWN, SAME_FAMILY};
use crate::records::tests::{connection, google_sign_in, id, oauth_client, service_account_key};
use crate::records::{Credentials, Method, RecordId};
use crate::store::{Change, Fencing, Store};
use crate::tests::{Rig, run};

fn open(rig: &Rig, home: CredentialHome) -> (Store, Keeper) {
    let fencing = match home {
        CredentialHome::Vault => Fencing::Exclusive,
        CredentialHome::Session => Fencing::Epoch,
    };
    let store = rig.open_with(families_for(home), fencing).unwrap();
    let keeper = Keeper::new(&store, home).unwrap();
    (store, keeper)
}

fn credential_keys(rig: &Rig) -> Vec<String> {
    rig.keys_text()
        .into_iter()
        .filter(|key| key.starts_with("credentials/"))
        .collect()
}

fn connection_keys(rig: &Rig) -> usize {
    rig.keys_text()
        .iter()
        .filter(|key| key.starts_with("connections/"))
        .count()
}

#[test]
fn on_desktop_a_connection_and_its_key_are_saved_in_one_batch_and_read_back() {
    covers!("SEC-001", "CON-010", "LOC-068");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let connection_id = id(1);
    let credential_id = id(2);
    let before = rig.kv.committed();
    run(keeper.save(
        &mut store,
        &connection_id,
        connection(Some(credential_id.clone())),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert_eq!(credential_keys(&rig).len(), 1);
    assert_eq!(
        run(keeper.connection(&store, &connection_id)).unwrap(),
        Some(connection(Some(credential_id.clone())))
    );
    let read = run(keeper.credential(&store, &credential_id))
        .unwrap()
        .unwrap();
    assert_eq!(format!("{read:?}"), format!("{:?}", service_account_key()));
}

#[test]
fn a_save_that_does_not_commit_leaves_neither_the_connection_nor_the_credential() {
    covers!("CON-054", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    // A connection of another kind first, so that both families' first batches are behind us.
    run(keeper.save(&mut store, &id(9), connection(None), None)).unwrap();
    rig.kv.cut_after(0);
    let credential_id = id(2);
    assert!(
        run(keeper.save(
            &mut store,
            &id(1),
            connection(Some(credential_id.clone())),
            Some((credential_id, service_account_key())),
        ))
        .is_err()
    );
    rig.kv.restore();
    assert!(credential_keys(&rig).is_empty());
    assert_eq!(connection_keys(&rig), 1, "the first connection only");
}

/// SEC-076: in a web-shaped configuration no code path writes a credential record. The store is
/// opened without the family, so even a direct write is refused, and a keeper refuses a store
/// that could hold one.
#[test]
fn in_a_web_shaped_configuration_no_credential_record_is_ever_written() {
    covers!("SEC-076", "SEC-001");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Session);
    let connection_id = id(1);
    let credential_id = id(2);
    run(keeper.save(
        &mut store,
        &connection_id,
        connection(Some(credential_id.clone())),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    assert!(credential_keys(&rig).is_empty(), "{:?}", rig.keys_text());
    assert!(
        rig.keys_text()
            .iter()
            .all(|key| !key.contains("credentials")),
        "not even a pointer of the family"
    );
    assert_eq!(connection_keys(&rig), 1);
    // Held for the session, in memory.
    assert!(
        run(keeper.credential(&store, &credential_id))
            .unwrap()
            .is_some()
    );
    // The store itself refuses the family.
    let refused =
        run(store.put::<Credentials>(credential_id.record_key(), oauth_client())).unwrap_err();
    assert_eq!(refused.code(), FAMILY_UNKNOWN);
    // Removing the connection drops the credential from memory.
    assert_eq!(
        run(keeper.remove(&mut store, &connection_id)).unwrap(),
        Removal::WithCredential
    );
    assert!(
        run(keeper.credential(&store, &credential_id))
            .unwrap()
            .is_none()
    );
    assert!(credential_keys(&rig).is_empty());
    // A keeper for the session refuses a store that has the family.
    let full = Rig::new()
        .open_with(families_for(CredentialHome::Vault), Fencing::Epoch)
        .unwrap();
    let error = Keeper::new(&full, CredentialHome::Session).unwrap_err();
    assert_eq!(error.code(), SESSION_STORE_HOLDS_CREDENTIALS);
}

#[test]
fn removing_the_last_connection_deletes_its_key_in_the_same_batch() {
    covers!("CON-054", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let credential_id = id(2);
    let (first, second) = (id(10), id(11));
    run(keeper.save(
        &mut store,
        &first,
        connection(Some(credential_id.clone())),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    // A second project reached with the same key (CON-014).
    run(keeper.save(
        &mut store,
        &second,
        connection(Some(credential_id.clone())),
        None,
    ))
    .unwrap();
    assert_eq!(
        run(keeper.remove(&mut store, &first)).unwrap(),
        Removal::ConnectionOnly
    );
    assert!(
        run(keeper.credential(&store, &credential_id))
            .unwrap()
            .is_some()
    );
    let before = rig.kv.committed();
    assert_eq!(
        run(keeper.remove(&mut store, &second)).unwrap(),
        Removal::WithCredential
    );
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert!(
        run(keeper.credential(&store, &credential_id))
            .unwrap()
            .is_none()
    );
    assert!(credential_keys(&rig).is_empty());
    assert_eq!(connection_keys(&rig), 0);
    let missing = run(keeper.remove(&mut store, &second)).unwrap_err();
    assert_eq!(missing.code(), NO_SUCH_CONNECTION);
}

#[test]
fn a_removal_that_does_not_commit_leaves_both_records() {
    covers!("CON-054", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let credential_id = id(2);
    let connection_id = id(1);
    run(keeper.save(
        &mut store,
        &connection_id,
        connection(Some(credential_id.clone())),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    rig.kv.cut_after(0);
    assert!(run(keeper.remove(&mut store, &connection_id)).is_err());
    rig.kv.restore();
    assert!(
        run(keeper.connection(&store, &connection_id))
            .unwrap()
            .is_some()
    );
    assert!(
        run(keeper.credential(&store, &credential_id))
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_google_sign_in_and_its_client_stay_when_the_last_connection_goes() {
    covers!("CON-054", "CON-132", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let client_id = id(20);
    let sign_in_id = id(21);
    let connection_id = id(22);
    // The client is saved with a connection that does not use it, as the sign-in package will
    // save it on its own; then the sign-in with the connection that uses it.
    run(keeper.save(&mut store, &id(23), connection(None), None)).unwrap();
    run(store.put::<Credentials>(client_id.record_key(), oauth_client())).unwrap();
    let mut signed_in = connection(Some(sign_in_id.clone()));
    signed_in.method = Method::GoogleSignIn;
    run(keeper.save(
        &mut store,
        &connection_id,
        signed_in,
        Some((sign_in_id.clone(), google_sign_in(client_id.clone()))),
    ))
    .unwrap();
    assert_eq!(
        run(keeper.remove(&mut store, &connection_id)).unwrap(),
        Removal::ConnectionOnly
    );
    assert!(
        run(keeper.credential(&store, &sign_in_id))
            .unwrap()
            .is_some()
    );
    assert!(
        run(keeper.credential(&store, &client_id))
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_connection_must_name_the_credential_saved_with_it() {
    covers!("CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let named = id(30);
    let other: RecordId = id(31);
    let mismatch = run(keeper.save(
        &mut store,
        &id(32),
        connection(Some(named.clone())),
        Some((other, service_account_key())),
    ))
    .unwrap_err();
    assert_eq!(mismatch.code(), CREDENTIAL_MISMATCH);
    // A credential that is not kept cannot be named alone either.
    let missing = run(keeper.save(&mut store, &id(33), connection(Some(named)), None)).unwrap_err();
    assert_eq!(missing.code(), CREDENTIAL_MISMATCH);
    assert!(
        rig.keys_text()
            .iter()
            .all(|key| !key.starts_with("connections/"))
    );
}

/// A batch of two families is one commit; naming one family twice is refused before anything is
/// written, since one family's changes belong in one list (CON-054).
#[test]
fn a_pair_of_writes_names_two_families() {
    covers!("CON-054");
    let rig = Rig::new();
    let (mut store, _) = open(&rig, CredentialHome::Vault);
    let before = rig.kv.committed();
    let error = run(store.write_pair::<Credentials, Credentials>(
        vec![Change::Put(id(1).record_key(), service_account_key())],
        vec![Change::Put(id(2).record_key(), oauth_client())],
    ))
    .unwrap_err();
    assert_eq!(error.code(), SAME_FAMILY);
    assert_eq!(rig.kv.committed(), before);
    assert!(credential_keys(&rig).is_empty());
}
