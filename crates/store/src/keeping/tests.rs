//! Keeping connections and credentials: where a credential goes on each platform (SEC-001,
//! SEC-076), saving and removing in one batch (CON-054, SEC-007), and the Google sign-in that
//! outlives its connections (CON-132).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the counts here are small and fixed by the test"
)]

use firecraft_model::SecretBytes;
use firecraft_testkit::covers;

use super::{
    CREDENTIAL_MISMATCH, Copies, CredentialHome, ID_MISMATCH, Keeper, NO_SUCH_CONNECTION,
    REPLACE_NEEDS_VAULT, Removal, SESSION_STORE_HOLDS_CREDENTIALS, Saved, families_for,
};
use crate::errors::{FAMILY_UNKNOWN, RECORD_CHANGED, SAME_FAMILY};
use crate::layout::RECORDS;
use crate::records::tests::{connection, google_sign_in, id, oauth_client, service_account_key};
use crate::records::{
    ConnectionRecord, Connections, CredentialRecord, Credentials, Method, RecordId, Secret,
};
use crate::store::{Change, Deletion, Fencing, Store};
use crate::tests::{Rig, run};

/// A connection record whose ID is `id`, the key it is saved under.
fn connection_of(id: &RecordId, credential: Option<RecordId>) -> ConnectionRecord {
    let mut record = connection(credential);
    record.id = id.clone();
    record
}

fn open(rig: &Rig, home: CredentialHome) -> (Store, Keeper) {
    let fencing = match home {
        CredentialHome::Vault => Fencing::Exclusive,
        CredentialHome::Session | CredentialHome::Passphrase => Fencing::Epoch,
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
        connection_of(&connection_id, Some(credential_id.clone())),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert_eq!(credential_keys(&rig).len(), 1);
    assert_eq!(
        run(keeper.connection(&store, &connection_id)).unwrap(),
        Some(connection_of(&connection_id, Some(credential_id.clone())))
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
    run(keeper.save(&mut store, &id(9), connection_of(&id(9), None), None)).unwrap();
    rig.kv.cut_after(0);
    let credential_id = id(2);
    assert!(
        run(keeper.save(
            &mut store,
            &id(1),
            connection_of(&id(1), Some(credential_id.clone())),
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
        connection_of(&connection_id, Some(credential_id.clone())),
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
        connection_of(&first, Some(credential_id.clone())),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    // A second project reached with the same key (CON-014).
    run(keeper.save(
        &mut store,
        &second,
        connection_of(&second, Some(credential_id.clone())),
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
        connection_of(&connection_id, Some(credential_id.clone())),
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
    run(keeper.save(&mut store, &id(23), connection_of(&id(23), None), None)).unwrap();
    run(store.put::<Credentials>(client_id.record_key(), oauth_client())).unwrap();
    let mut signed_in = connection_of(&connection_id, Some(sign_in_id.clone()));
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
        connection_of(&id(32), Some(named.clone())),
        Some((other, service_account_key())),
    ))
    .unwrap_err();
    assert_eq!(mismatch.code(), CREDENTIAL_MISMATCH);
    // A credential that is not kept cannot be named alone either.
    let missing = run(keeper.save(
        &mut store,
        &id(33),
        connection_of(&id(33), Some(named)),
        None,
    ))
    .unwrap_err();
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

fn saved_with_key(rig: &Rig, connection_seed: u64, credential_seed: u64) -> (Store, Keeper) {
    let (mut store, keeper) = open(rig, CredentialHome::Vault);
    let credential_id = id(credential_seed);
    run(keeper.save(
        &mut store,
        &id(connection_seed),
        connection_of(&id(connection_seed), Some(credential_id.clone())),
        Some((credential_id, service_account_key())),
    ))
    .unwrap();
    (store, keeper)
}

/// Replacing a connection's key (CON-101) removes the last use of the old one, so the old key is
/// deleted in the same batch that saves the new one, and removing the connection later leaves no
/// key behind (SEC-007, CON-054).
#[test]
fn a_replaced_key_is_deleted_with_the_write_that_replaces_it() {
    covers!("SEC-007", "CON-054", "CON-101");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    let (old, new) = (id(2), id(3));
    let before = rig.kv.committed();
    run(keeper.save(
        &mut store,
        &id(1),
        connection_of(&id(1), Some(new.clone())),
        Some((new.clone(), service_account_key())),
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert!(run(keeper.credential(&store, &old)).unwrap().is_none());
    assert!(run(keeper.credential(&store, &new)).unwrap().is_some());
    assert_eq!(credential_keys(&rig).len(), 1);
    assert_eq!(
        run(keeper.remove(&mut store, &id(1))).unwrap(),
        Removal::WithCredential
    );
    assert!(
        credential_keys(&rig).is_empty(),
        "no key outlives every connection"
    );
}

#[test]
fn a_connection_saved_without_its_key_deletes_the_key_it_named() {
    covers!("SEC-007", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    run(keeper.save(&mut store, &id(1), connection_of(&id(1), None), None)).unwrap();
    assert!(run(keeper.credential(&store, &id(2))).unwrap().is_none());
    assert!(credential_keys(&rig).is_empty());
}

#[test]
fn a_replaced_key_that_another_connection_uses_is_kept() {
    covers!("SEC-007", "CON-054", "CON-014");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    run(keeper.save(&mut store, &id(4), connection_of(&id(4), Some(id(2))), None)).unwrap();
    run(keeper.save(
        &mut store,
        &id(1),
        connection_of(&id(1), Some(id(3))),
        Some((id(3), service_account_key())),
    ))
    .unwrap();
    assert!(run(keeper.credential(&store, &id(2))).unwrap().is_some());
    assert_eq!(credential_keys(&rig).len(), 2);
}

#[test]
fn a_replaced_google_sign_in_is_kept_until_it_is_signed_out() {
    covers!("SEC-007", "CON-132");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let (client, sign_in) = (id(20), id(21));
    run(keeper.save(&mut store, &id(23), connection_of(&id(23), None), None)).unwrap();
    run(store.put::<Credentials>(client.record_key(), oauth_client())).unwrap();
    let mut signed_in = connection_of(&id(22), Some(sign_in.clone()));
    signed_in.method = Method::GoogleSignIn;
    run(keeper.save(
        &mut store,
        &id(22),
        signed_in,
        Some((sign_in.clone(), google_sign_in(client))),
    ))
    .unwrap();
    run(keeper.save(
        &mut store,
        &id(22),
        connection_of(&id(22), Some(id(24))),
        Some((id(24), service_account_key())),
    ))
    .unwrap();
    assert!(run(keeper.credential(&store, &sign_in)).unwrap().is_some());
    assert_eq!(credential_keys(&rig).len(), 3);
}

#[test]
fn the_same_key_saved_again_deletes_nothing() {
    covers!("SEC-007", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    run(keeper.save(&mut store, &id(1), connection_of(&id(1), Some(id(2))), None)).unwrap();
    run(keeper.save(
        &mut store,
        &id(1),
        connection_of(&id(1), Some(id(2))),
        Some((id(2), service_account_key())),
    ))
    .unwrap();
    assert!(run(keeper.credential(&store, &id(2))).unwrap().is_some());
    assert_eq!(credential_keys(&rig).len(), 1);
}

/// A new connection has no earlier credential: saving it deletes nothing, even a key that no
/// connection names.
#[test]
fn a_new_connection_deletes_nothing() {
    covers!("SEC-007", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    let before = rig.kv.committed();
    run(keeper.save(
        &mut store,
        &id(5),
        connection_of(&id(5), Some(id(6))),
        Some((id(6), service_account_key())),
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert_eq!(credential_keys(&rig).len(), 2);
}

/// Reading the stored connection fails: the save fails and writes nothing, so a key is never
/// left behind or deleted on a guess.
#[test]
fn a_save_that_cannot_read_the_stored_connection_writes_nothing() {
    covers!("SEC-007", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    let stored = rig
        .keys_text()
        .into_iter()
        .find(|key| key.starts_with("connections/g"))
        .unwrap();
    rig.kv.tamper(
        RECORDS,
        stored.clone().into_bytes(),
        b"not a sealed record".to_vec(),
    );
    let before = rig.kv.committed();
    assert!(
        run(keeper.save(
            &mut store,
            &id(1),
            connection_of(&id(1), Some(id(3))),
            Some((id(3), service_account_key())),
        ))
        .is_err()
    );
    assert_eq!(rig.kv.committed(), before);
    assert_eq!(credential_keys(&rig).len(), 1);
}

#[test]
fn in_the_session_a_replaced_key_is_dropped_from_memory() {
    covers!("SEC-007", "SEC-076", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Session);
    for credential in [2, 3] {
        run(keeper.save(
            &mut store,
            &id(1),
            connection_of(&id(1), Some(id(credential))),
            Some((id(credential), service_account_key())),
        ))
        .unwrap();
    }
    assert!(run(keeper.credential(&store, &id(2))).unwrap().is_none());
    assert!(run(keeper.credential(&store, &id(3))).unwrap().is_some());
}

const RENEWED_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";

/// A signed-in account kept in the vault, and the keeper.
fn signed_in(rig: &Rig) -> (Store, Keeper, RecordId) {
    let (mut store, keeper) = open(rig, CredentialHome::Vault);
    let sign_in = id(41);
    let mut connection_record = connection_of(&id(40), Some(sign_in.clone()));
    connection_record.method = Method::GoogleSignIn;
    run(keeper.save(
        &mut store,
        &id(40),
        connection_record,
        Some((sign_in.clone(), google_sign_in(id(42)))),
    ))
    .unwrap();
    (store, keeper, sign_in)
}

fn renewed() -> CredentialRecord {
    let mut record = google_sign_in(id(42));
    if let CredentialRecord::GoogleSignIn(sign_in) = &mut record {
        sign_in.scopes = vec![String::from(RENEWED_SCOPE)];
    }
    record
}

fn scopes_of(keeper: &Keeper, store: &Store, credential: &RecordId) -> Option<Vec<String>> {
    match run(keeper.credential(store, credential)).unwrap()? {
        CredentialRecord::GoogleSignIn(sign_in) => Some(sign_in.scopes.clone()),
        _ => None,
    }
}

/// A renewal's step rewrites the credential it read when nothing changed it meanwhile (CON-135).
#[test]
fn a_credential_still_as_read_is_replaced_in_one_batch() {
    covers!("CON-135");
    let rig = Rig::new();
    let (mut store, keeper, sign_in) = signed_in(&rig);
    let read = run(keeper.credential_as_read(&store, &sign_in))
        .unwrap()
        .unwrap();
    let before = rig.kv.committed();
    let _written = run(keeper.replace_credential(&mut store, &sign_in, &read, renewed())).unwrap();
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert_eq!(
        scopes_of(&keeper, &store, &sign_in),
        Some(vec![String::from(RENEWED_SCOPE)])
    );
}

/// The account was signed out (or its connection removed) after the step read the credential:
/// the step writes nothing and the credential is not written back (CON-054, SEC-007). The removal
/// lands just before the batch is checked, so the store's own precondition is what refuses it.
#[test]
fn a_credential_removed_meanwhile_is_not_written_back() {
    covers!("CON-135", "CON-054", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper, sign_in) = signed_in(&rig);
    let read = run(keeper.credential_as_read(&store, &sign_in))
        .unwrap()
        .unwrap();
    let stored = credential_keys(&rig).pop().unwrap();
    rig.kv.interject_removal(RECORDS, stored.into_bytes());
    let before = rig.kv.committed();
    let error = run(keeper.replace_credential(&mut store, &sign_in, &read, renewed())).unwrap_err();
    assert_eq!(error.code(), RECORD_CHANGED);
    assert_eq!(rig.kv.committed(), before);
    assert!(run(keeper.credential(&store, &sign_in)).unwrap().is_none());
    assert!(credential_keys(&rig).is_empty());
}

/// The credential was replaced meanwhile (signed in again): the step does not overwrite it.
#[test]
fn a_credential_replaced_meanwhile_is_not_overwritten() {
    covers!("CON-135", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper, sign_in) = signed_in(&rig);
    let read = run(keeper.credential_as_read(&store, &sign_in))
        .unwrap()
        .unwrap();
    // Saved again through the keeper: another seal of the same record, so other stored bytes.
    run(keeper.save(
        &mut store,
        &id(40),
        {
            let mut record = connection_of(&id(40), Some(sign_in.clone()));
            record.method = Method::GoogleSignIn;
            record
        },
        Some((sign_in.clone(), google_sign_in(id(42)))),
    ))
    .unwrap();
    let before = rig.kv.committed();
    let error = run(keeper.replace_credential(&mut store, &sign_in, &read, renewed())).unwrap_err();
    assert_eq!(error.code(), RECORD_CHANGED);
    assert_eq!(rig.kv.committed(), before);
    assert_eq!(
        scopes_of(&keeper, &store, &sign_in),
        Some(vec![String::from(
            "https://www.googleapis.com/auth/firebase.readonly"
        )])
    );
    // The same, when the replacement lands just before the batch is checked.
    let read = run(keeper.credential_as_read(&store, &sign_in))
        .unwrap()
        .unwrap();
    let stored = credential_keys(&rig).pop().unwrap();
    let other = rig.value(&stored).map(|mut bytes| {
        if let Some(last) = bytes.last_mut() {
            *last ^= 1;
        }
        bytes
    });
    rig.kv
        .interject(RECORDS, stored.into_bytes(), other.unwrap());
    let error = run(keeper.replace_credential(&mut store, &sign_in, &read, renewed())).unwrap_err();
    assert_eq!(error.code(), RECORD_CHANGED);
}

#[test]
fn in_the_session_no_credential_is_replaced_on_condition() {
    covers!("CON-135", "SEC-076");
    let rig = Rig::new();
    let (store, keeper) = open(&rig, CredentialHome::Session);
    let error = run(keeper.credential_as_read(&store, &id(1))).unwrap_err();
    assert_eq!(error.code(), REPLACE_NEEDS_VAULT);
}

/// A connection saved under its own ID, as the engine saves every connection.
fn own(
    connection_seed: u64,
    credential: Option<RecordId>,
) -> (RecordId, crate::records::ConnectionRecord) {
    let connection_id = id(connection_seed);
    let mut record = connection(credential);
    record.id = connection_id.clone();
    (connection_id, record)
}

/// Settings and order are written for several connections in one batch; a connection that is not
/// stored, or one whose credential would change, writes nothing (CON-061).
#[test]
fn connections_are_rewritten_in_one_batch_only_as_they_are_stored() {
    covers!("SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let credential_id = id(2);
    let (first, first_record) = own(10, Some(credential_id.clone()));
    let (second, second_record) = own(11, None);
    run(keeper.save(
        &mut store,
        &first,
        first_record.clone(),
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    run(keeper.save(&mut store, &second, second_record.clone(), None)).unwrap();
    let mut renamed = first_record.clone();
    renamed.name = String::from("renamed");
    renamed.position = 1;
    let mut moved = second_record.clone();
    moved.position = 0;
    let before = rig.kv.committed();
    run(keeper.save_connections(
        &mut store,
        vec![
            (first.clone(), renamed.clone()),
            (second.clone(), moved.clone()),
        ],
    ))
    .unwrap();
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert_eq!(
        run(keeper.connection(&store, &first)).unwrap(),
        Some(renamed.clone())
    );
    assert_eq!(
        run(keeper.connection(&store, &second)).unwrap(),
        Some(moved)
    );
    let before = rig.kv.committed();
    let mut other_key = renamed.clone();
    other_key.credential = Some(id(3));
    let error =
        run(keeper.save_connections(&mut store, vec![(first.clone(), other_key)])).unwrap_err();
    assert_eq!(error.code(), CREDENTIAL_MISMATCH);
    let (unknown, unknown_record) = own(12, None);
    let error = run(keeper.save_connections(
        &mut store,
        vec![(first.clone(), renamed.clone()), (unknown, unknown_record)],
    ))
    .unwrap_err();
    assert_eq!(error.code(), NO_SUCH_CONNECTION);
    assert_eq!(rig.kv.committed(), before, "nothing written");
    assert_eq!(
        run(keeper.connection(&store, &first)).unwrap(),
        Some(renamed)
    );
}

/// Removing a key removes every connection that uses it in the same batch, and leaves the
/// others; a Google sign-in is not removed this way (CON-054, CON-106, SEC-007).
#[test]
fn removing_a_key_removes_its_connections_in_one_batch() {
    covers!("CON-054", "CON-106", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let credential_id = id(2);
    let (first, first_record) = own(10, Some(credential_id.clone()));
    let (second, second_record) = own(11, Some(credential_id.clone()));
    let (other, other_record) = own(12, None);
    run(keeper.save(
        &mut store,
        &first,
        first_record,
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    run(keeper.save(&mut store, &second, second_record, None)).unwrap();
    run(keeper.save(&mut store, &other, other_record, None)).unwrap();
    // A removal that does not commit leaves everything.
    rig.kv.cut_after(0);
    assert!(run(keeper.remove_credential(&mut store, &credential_id)).is_err());
    rig.kv.restore();
    assert_eq!(credential_keys(&rig).len(), 1);
    assert_eq!(connection_keys(&rig), 3);
    let before = rig.kv.committed();
    let mut removed = run(keeper.remove_credential(&mut store, &credential_id)).unwrap();
    removed.sort();
    let mut expected = vec![first, second];
    expected.sort();
    assert_eq!(removed, expected);
    assert_eq!(rig.kv.committed(), before + 1, "one batch");
    assert!(credential_keys(&rig).is_empty());
    assert_eq!(connection_keys(&rig), 1);
    assert!(run(keeper.connection(&store, &other)).unwrap().is_some());
    // Gone, or a Google sign-in: refused, nothing written.
    let error = run(keeper.remove_credential(&mut store, &credential_id)).unwrap_err();
    assert_eq!(error.code(), CREDENTIAL_MISMATCH);
    let signed_in = id(20);
    let (user, mut user_record) = own(21, Some(signed_in.clone()));
    user_record.method = Method::GoogleSignIn;
    run(keeper.save(
        &mut store,
        &user,
        user_record,
        Some((signed_in.clone(), google_sign_in(id(22)))),
    ))
    .unwrap();
    let before = rig.kv.committed();
    let error = run(keeper.remove_credential(&mut store, &signed_in)).unwrap_err();
    assert_eq!(error.code(), CREDENTIAL_MISMATCH);
    assert_eq!(rig.kv.committed(), before);
}

/// In the session, removing a key drops it from memory with its connections.
#[test]
fn in_the_session_removing_a_key_drops_it_with_its_connections() {
    covers!("SEC-076", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Session);
    let credential_id = id(2);
    let (first, first_record) = own(10, Some(credential_id.clone()));
    run(keeper.save(
        &mut store,
        &first,
        first_record,
        Some((credential_id.clone(), service_account_key())),
    ))
    .unwrap();
    assert_eq!(
        run(keeper.remove_credential(&mut store, &credential_id)).unwrap(),
        vec![first]
    );
    assert!(
        run(keeper.credential(&store, &credential_id))
            .unwrap()
            .is_none()
    );
    assert_eq!(connection_keys(&rig), 0);
}

/// Saves connection `id`, naming `credential`, then makes its stored record one that cannot be
/// read (LOC-015). Keys are not readable, so its key is the one the save added.
fn save_unreadable(
    rig: &Rig,
    store: &mut crate::Store,
    keeper: &Keeper,
    id: &RecordId,
    credential: RecordId,
) {
    let before = rig.keys_text();
    run(keeper.save(store, id, connection_of(id, Some(credential)), None)).unwrap();
    let added = rig
        .keys_text()
        .into_iter()
        .find(|key| key.starts_with("connections/") && !before.contains(key))
        .unwrap();
    // Bytes that fail authentication: the record is set aside, not read.
    rig.kv.tamper(RECORDS, added.into_bytes(), vec![1; 40]);
}

/// A connection that cannot be read may name the credential: removing the last readable user
/// keeps the key, and says so, rather than leave a record that names a key that is gone
/// (LOC-015, SEC-007).
#[test]
fn a_key_an_unreadable_connection_may_name_is_kept_when_the_last_readable_user_goes() {
    covers!("LOC-015", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    let given_up = |store: &crate::Store| run(keeper.given_up(store, &id(1))).unwrap().unwrap();
    assert!(given_up(&store).destroyed && given_up(&store).on_device);
    save_unreadable(&rig, &mut store, &keeper, &id(4), id(2));
    let told = given_up(&store);
    assert!(told.kept_for_unreadable && !told.destroyed, "{told:?}");
    let removal = run(keeper.remove(&mut store, &id(1))).unwrap();
    assert!(
        run(keeper.credential(&store, &id(2))).unwrap().is_some(),
        "the key is kept"
    );
    assert_eq!(removal, Removal::KeptForUnreadable);
    assert_eq!(credential_keys(&rig).len(), 1);
}

/// The same when the last readable user's key is replaced: the old key stays, and the save says
/// why (LOC-015, SEC-007).
#[test]
fn a_replaced_key_an_unreadable_connection_may_name_is_kept() {
    covers!("LOC-015", "SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = saved_with_key(&rig, 1, 2);
    save_unreadable(&rig, &mut store, &keeper, &id(4), id(2));
    let saved = run(keeper.save(
        &mut store,
        &id(1),
        connection_of(&id(1), Some(id(3))),
        Some((id(3), service_account_key())),
    ))
    .unwrap();
    assert!(
        run(keeper.credential(&store, &id(2))).unwrap().is_some(),
        "the old key is kept"
    );
    assert_eq!(saved, Saved::OldKeptForUnreadable);
    assert_eq!(credential_keys(&rig).len(), 2);
}

/// A record is saved only under its own ID, so that the counts of a credential's users, which
/// read the records, are those of the keys (SEC-007).
#[test]
fn a_connection_is_saved_only_under_its_own_id() {
    covers!("SEC-007");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let refused =
        run(keeper.save(&mut store, &id(5), connection_of(&id(6), None), None)).unwrap_err();
    assert_eq!(refused.code(), ID_MISMATCH);
    assert_eq!(connection_keys(&rig), 0);
}

/// A service account key whose sealed form `signer` imported from `text`.
fn held_key(signer: &firecraft_ports::fakes::FakeSigner, text: &[u8]) -> CredentialRecord {
    use firecraft_ports::Signer as _;
    let sealed = run(signer.import(firecraft_model::SecretBytes::new(text.to_vec()))).unwrap();
    let CredentialRecord::ServiceAccountKey(mut record) = service_account_key() else {
        panic!("the fixture is a service account key");
    };
    record.sealed_key = crate::records::Secret::new(firecraft_model::SecretBytes::new(
        sealed.as_bytes().to_vec(),
    ));
    CredentialRecord::ServiceAccountKey(record)
}

/// Whether `signer` still holds the key of `record`.
fn holds(signer: &firecraft_ports::fakes::FakeSigner, record: &CredentialRecord) -> bool {
    let CredentialRecord::ServiceAccountKey(key) = record else {
        panic!("a service account key");
    };
    signer.holds(&key.signing_key())
}

/// In the session the signer holds each key apart from its handle (the web, SEC-003): it lets
/// go of the key when the session drops the credential, by a replacement, a removal, or the end
/// of the keeper, and of no other (CON-054, SEC-076, SEC-092).
#[test]
fn in_the_session_the_signer_lets_go_of_every_key_the_session_drops() {
    covers!("SEC-076", "CON-054", "SEC-092");
    let rig = Rig::new();
    let signer = firecraft_ports::fakes::FakeSigner::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Session);
    let keeper = keeper.releasing_through(std::sync::Arc::new(signer.clone()));
    let first = held_key(&signer, b"first");
    let second = held_key(&signer, b"second");
    let third = held_key(&signer, b"third");
    for (credential, record) in [(2, &first), (3, &second)] {
        run(keeper.save(
            &mut store,
            &id(1),
            connection_of(&id(1), Some(id(credential))),
            Some((id(credential), record.duplicate())),
        ))
        .unwrap();
    }
    assert!(!holds(&signer, &first), "the replaced key is let go of");
    assert!(holds(&signer, &second));
    run(keeper.save(
        &mut store,
        &id(4),
        connection_of(&id(4), Some(id(5))),
        Some((id(5), third.duplicate())),
    ))
    .unwrap();
    assert_eq!(
        run(keeper.remove(&mut store, &id(1))).unwrap(),
        Removal::WithCredential
    );
    assert!(!holds(&signer, &second), "the removed key is let go of");
    assert!(holds(&signer, &third), "a key still in use is kept");
    assert_eq!(signer.releases(), 2);
    drop(keeper);
    assert!(!holds(&signer, &third), "the session's keys end with it");
    assert_eq!(signer.releases(), 3);
}

/// A key file that names no key: on the desktop the keys themselves are compared (SEC-076).
#[test]
fn keys_without_an_id_are_compared_themselves() {
    covers!("SEC-076", "SEC-007", "CON-054");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let mut save = |at: u64, seed: u8, account: &str, key_id: Option<&str>| {
        let CredentialRecord::ServiceAccountKey(mut key) = service_account_key() else {
            panic!("not a key");
        };
        key.client_email = account.to_owned();
        key.key_id = key_id.map(str::to_owned);
        key.sealed_key = Secret::new(SecretBytes::new(vec![seed; 8]));
        let credential = id(at + 10);
        let connection = connection_of(&id(at), Some(credential.clone()));
        let credential = (credential, CredentialRecord::ServiceAccountKey(key));
        run(keeper.save(&mut store, &id(at), connection, Some(credential))).unwrap();
    };
    save(1, 1, "one@example.com", None);
    save(2, 1, "one@example.com", None);
    // Another key of the account, the same one from a file that names it, and another account's.
    save(3, 2, "one@example.com", None);
    save(4, 1, "one@example.com", Some("0123"));
    save(5, 1, "two@example.com", None);
    let copies = |at: u64| {
        run(keeper.given_up(&store, &id(at)))
            .unwrap()
            .unwrap()
            .copies
    };
    assert_eq!(
        copies(1),
        Copies {
            same: 2,
            perhaps: 0
        }
    );
    assert_eq!(copies(3), Copies::default());
}

/// A Google sign-in that is gone already is signed out, with its connections; one that cannot be read,
/// or a key in its place, is not taken for that (CON-106).
#[test]
fn a_sign_in_is_gone_only_when_nothing_is_kept_in_its_place() {
    covers!("CON-106");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let account = id(20);
    let connection = connection_of(&id(1), Some(account.clone()));
    run(store.put::<Connections>(id(1).record_key(), connection)).unwrap();
    let before = rig.kv.committed();
    assert_eq!(run(keeper.sign_out(&mut store, &id(21))).unwrap(), []);
    assert_eq!(rig.kv.committed(), before, "nothing to write");
    assert_eq!(run(keeper.sign_out(&mut store, &account)).unwrap(), [id(1)]);
    assert!(run(keeper.connection(&store, &id(1))).unwrap().is_none());

    let CredentialRecord::ServiceAccountKey(mut key) = service_account_key() else {
        panic!("not a key");
    };
    key.id = Some(account.clone());
    let key = CredentialRecord::ServiceAccountKey(key);
    run(store.put::<Credentials>(account.record_key(), key)).unwrap();
    let error = run(keeper.sign_out(&mut store, &account)).unwrap_err();
    assert_eq!(error.code(), CREDENTIAL_MISMATCH);
    let [stored] = &credential_keys(&rig)[..] else {
        panic!("one credential is kept");
    };
    let stored = stored.clone().into_bytes();
    rig.kv.tamper(RECORDS, stored, vec![1; 40]);
    let error = run(keeper.sign_out(&mut store, &account)).unwrap_err();
    assert_eq!(error.code(), CREDENTIAL_MISMATCH, "it cannot be read");
}

/// Signing out removes the connections that were confirmed to go; any other of the account stays,
/// without a credential (CON-106, CON-109).
#[test]
fn a_connection_that_was_not_named_outlives_the_sign_out() {
    covers!("CON-106", "CON-109");
    let rig = Rig::new();
    let (mut store, keeper) = open(&rig, CredentialHome::Vault);
    let CredentialRecord::GoogleSignIn(sign_in) = google_sign_in(id(22)) else {
        panic!("not a sign-in");
    };
    let account = sign_in.id.clone();
    let sign_in = CredentialRecord::GoogleSignIn(sign_in);
    let _written = run(keeper.keep_credential(&mut store, sign_in)).unwrap();
    for at in [1, 2] {
        let connection = connection_of(&id(at), Some(account.clone()));
        run(keeper.save(&mut store, &id(at), connection, None)).unwrap();
    }
    let named = [id(1)];
    let ended = keeper.sign_out_with(&mut store, &account, &named, Deletion::new());
    let ended = run(ended).unwrap();
    assert_eq!((ended.removed, ended.left), (vec![id(1)], vec![id(2)]));
    assert!(run(keeper.connection(&store, &id(1))).unwrap().is_none());
    let left = run(keeper.connection(&store, &id(2))).unwrap().unwrap();
    assert_eq!(left.credential, None);
    assert!(run(keeper.credential(&store, &account)).unwrap().is_none());
}
