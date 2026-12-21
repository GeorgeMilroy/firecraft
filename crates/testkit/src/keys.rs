//! The rule of the `KeyProtector` port that fences its deletions (ARC-045, LOC-067), written
//! against the port alone, so that every adapter is held to it: the fake, the desktop's protector
//! and the browser's.
//!
//! `forget` and `retain` take a condition on a record of the store whose keys they are, as
//! `make_backup` does. The rule:
//!
//! - when the condition does not hold, the call deletes nothing: the key it names still seals
//!   and opens afterwards. An adapter that deletes keys (the web, the fake) fails with
//!   `kv.precondition.failed`; one that never deletes a key (desktop, whose keys are derived)
//!   may succeed, having deleted nothing;
//! - when the condition holds, an adapter that deletes keys deletes exactly what it would with no
//!   condition: a seal under the key fails with `keys.no_such_key` afterwards.
//!
//! An adapter's test calls [`deletions_hold_to_their_condition`] with a protector whose device
//! keys exist, the store whose records the condition reads, the table of that store the condition
//! names (the browser checks it in the transaction of the deletion, so it must be the store's
//! records), and whether the adapter deletes keys.

use firecraft_model::Error;
use firecraft_ports::keys::NO_SUCH_KEY;
use firecraft_ports::kv::PRECONDITION_FAILED;
use firecraft_ports::{KeyFamily, KeyId, KeyProtector, KvStore, Precondition, Table, WriteBatch};

/// The family the check prepares its keys in.
const FAMILY: KeyFamily = KeyFamily::new("key_fence_check");

/// The record the conditions name.
const RECORD: &[u8] = b"epoch";

fn condition(table: Table, expected: &[u8]) -> Option<Precondition> {
    Some(Precondition {
        table,
        key: RECORD.to_vec(),
        expected: Some(expected.to_vec()),
    })
}

fn describe(error: &Error) -> String {
    format!("{} {}", error.category().as_str(), error.code().as_str())
}

/// Whether a seal under `key` succeeds, or the error it fails with.
async fn seals(keys: &dyn KeyProtector, key: KeyId) -> Result<(), Error> {
    keys.seal(key, [7; 12], b"fenced", b"key fence")
        .await
        .map(|_| ())
}

/// A call whose condition does not hold: refused, or (on an adapter that deletes no key)
/// accepted; never another failure.
fn refused_or_kept(outcome: Result<(), Error>, deletes: bool, what: &str) -> Result<(), String> {
    match outcome {
        Err(error) if error.code() == PRECONDITION_FAILED => Ok(()),
        Ok(()) if !deletes => Ok(()),
        Ok(()) => Err(format!(
            "{what} under a condition that does not hold: succeeded, not {}",
            PRECONDITION_FAILED.as_str()
        )),
        Err(error) => Err(format!(
            "{what} under a condition that does not hold: {}, not {}",
            describe(&error),
            PRECONDITION_FAILED.as_str()
        )),
    }
}

/// Checks the rule of the module documentation on `keys`, whose device keys must exist, with
/// the conditions read in `kv`. `deletes` says whether the adapter deletes keys at all. Returns
/// the steps it went through, or the first that went otherwise.
///
/// # Errors
///
/// A description of the step that broke the rule.
pub async fn deletions_hold_to_their_condition(
    keys: &dyn KeyProtector,
    kv: &dyn KvStore,
    table: Table,
    deletes: bool,
) -> Result<String, String> {
    let first = KeyId::Family {
        family: FAMILY,
        generation: 1,
    };
    let second = KeyId::Family {
        family: FAMILY,
        generation: 2,
    };
    for key in [first, second] {
        keys.prepare(key)
            .await
            .map_err(|error| format!("prepare: {}", describe(&error)))?;
    }
    kv.write(WriteBatch::new().put(table, RECORD.to_vec(), b"held".to_vec()))
        .await
        .map_err(|error| format!("write the record: {}", describe(&error)))?;

    refused_or_kept(
        keys.forget(first, condition(table, b"taken over")).await,
        deletes,
        "forget",
    )?;
    refused_or_kept(
        keys.retain(Some(FAMILY), Vec::new(), condition(table, b"taken over"))
            .await,
        deletes,
        "retain",
    )?;
    for key in [first, second] {
        seals(keys, key).await.map_err(|error| {
            format!(
                "a key was deleted under a condition that does not hold: {}",
                describe(&error)
            )
        })?;
    }

    keys.forget(first, condition(table, b"held"))
        .await
        .map_err(|error| format!("forget under a condition that holds: {}", describe(&error)))?;
    keys.retain(Some(FAMILY), Vec::new(), condition(table, b"held"))
        .await
        .map_err(|error| format!("retain under a condition that holds: {}", describe(&error)))?;
    if deletes {
        for key in [first, second] {
            match seals(keys, key).await {
                Err(error) if error.code() == NO_SUCH_KEY => {}
                Ok(()) => {
                    return Err(String::from("a key was kept under a condition that holds"));
                }
                Err(error) => {
                    return Err(format!(
                        "a seal under a dropped key: {}, not {}",
                        describe(&error),
                        NO_SUCH_KEY.as_str()
                    ));
                }
            }
        }
        Ok(String::from(
            "forget and retain under another epoch: refused with kv.precondition.failed, both \
             keys kept; under the epoch held: both keys dropped",
        ))
    } else {
        Ok(String::from(
            "forget and retain deleted nothing, under another epoch and under the epoch held",
        ))
    }
}
