//! Setting, changing and removing the web passphrase over the in-memory vault (SEC-130,
//! ADR-0018): what each writes in its one batch, what refuses it, and what an interruption on
//! either side of the commit leaves.

use std::sync::Arc;

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::fakes::{FakeClock, FakeKvStore, FakeRandom, FakeSigner, FakeVault};
use firecraft_ports::kv::BACKUP_UNFENCED;
use firecraft_ports::vault::{self, VaultState};
use firecraft_ports::{KvEntry, KvStore, Precondition, Signer, Unlocking, Vault, WriteBatch};
use firecraft_testkit::covers;

use super::families::write_m2_families;
use super::run;
use crate::activity::{Activity, UndoSnapshots};
use crate::errors::{PREMIGRATION_NOT_REMOVED, STORE_LOST};
use crate::family::{CONNECTIONS, CREDENTIALS, FAMILIES, Family, FamilySpec, SETTINGS};
use crate::keeping::{Copies, CredentialHome, Keeper, NOT_SAVED_HERE, Removal};
use crate::layout::RECORDS;
use crate::queries::{KnownNames, QueryHistory, SavedQueries};
use crate::records::tests::{connection, id};
use crate::records::{ConnectionRecord, Secret, ServiceAccountKeyRecord};
use crate::records::{Connections, CredentialRecord, Credentials, RecordId};
use crate::store::{Change, Fencing, Found, Ports, RecordKey, SavedCredentials, Store};
use crate::usage::UsageHistory;
use crate::workspace::{SavedViews, Session};

const PASS: &str = "synthetic passphrase one";
const OTHER: &str = "synthetic passphrase two";
const PEM: &str = "synthetic-private-key-text";

/// The settings, whose record type is the engine's.
struct Settings;

impl Family for Settings {
    const SPEC: FamilySpec = SETTINGS;
    type Record = serde_json::Value;
}

fn secret(text: &str) -> SecretBytes {
    SecretBytes::new(text.as_bytes().to_vec())
}

/// What the key table holds under a name; nothing where a key object cannot be read.
type Kept = (String, Option<Vec<u8>>);

/// A browser: its database, and the page's signer.
struct Browser {
    kv: FakeKvStore,
    random: FakeRandom,
    signer: FakeSigner,
}

/// One tab: its vault, whose clones share what it holds.
struct Tab {
    keys: FakeVault,
    ports: Ports,
}

impl Browser {
    fn new() -> Self {
        Self {
            kv: FakeKvStore::whole_store(),
            random: FakeRandom::with_seed(1),
            signer: FakeSigner::new(),
        }
    }

    /// A page just loaded: it holds no key.
    fn tab(&self) -> Tab {
        self.signer.forget_all();
        let keys = FakeVault::new(&self.kv, &self.signer);
        let ports = Ports {
            kv: Arc::new(self.kv.clone()),
            keys: Arc::new(keys.clone()),
            random: Arc::new(self.random.clone()),
            clock: Arc::new(FakeClock::default()),
        };
        Tab { keys, ports }
    }

    fn entries(&self) -> Vec<KvEntry> {
        self.kv.entries(RECORDS)
    }

    /// Everything a reload finds: records and keys.
    fn all(&self) -> (Vec<KvEntry>, Vec<Kept>) {
        let keys = FakeVault::new(&self.kv, &self.signer);
        let names = keys.names(false);
        let kept = names
            .into_iter()
            .map(|name| (name.clone(), keys.value(&name)))
            .collect();
        (self.entries(), kept)
    }

    /// Makes the copy of LOC-022, as a migration would.
    fn copy(&self) {
        let always = Precondition {
            table: RECORDS,
            key: b"not a store key".to_vec(),
            expected: None,
        };
        run(self.kv.make_backup(Some(always))).unwrap();
    }
}

impl Tab {
    fn state(&self) -> VaultState {
        run(Vault::state(&self.keys)).unwrap()
    }

    fn unlock(&self, passphrase: &str) -> Result<(), Error> {
        self.unlock_as(passphrase, false)
    }

    fn unlock_as(&self, passphrase: &str, renew: bool) -> Result<(), Error> {
        let families = FAMILIES.iter().map(|spec| spec.key_family()).collect();
        run(self.keys.unlock(
            secret(passphrase),
            Unlocking {
                families,
                renew,
                below_root: false,
            },
        ))
    }

    fn open(&self) -> Result<Store, Error> {
        run(Store::open(self.ports.clone(), &FAMILIES, Fencing::Epoch))
    }
}

/// A store with a record or more of every family, and no passphrase.
fn filled(browser: &Browser) -> (Tab, Store) {
    let tab = browser.tab();
    let mut store = tab.open().unwrap();
    write_m2_families(&mut store);
    let settings = serde_json::json!({"theme": "dark"});
    run(store.put::<Settings>(RecordKey::Natural(Vec::new()), settings)).unwrap();
    run(store.put::<Connections>(id(1).record_key(), connection_of(&id(1), None))).unwrap();
    (tab, store)
}

fn connection_of(id: &RecordId, credential: Option<RecordId>) -> ConnectionRecord {
    let mut record = connection(credential);
    record.id = id.clone();
    record
}

/// Every record of every family, as text, with the numbers of those read in order.
fn contents(store: &Store) -> Vec<String> {
    fn of<F: Family>(store: &Store, into: &mut Vec<String>) {
        let listing = run(store.list::<F>()).unwrap();
        assert!(listing.unreadable.is_empty(), "{}", F::SPEC.id());
        let mut family: Vec<String> = listing
            .records
            .iter()
            .map(|listed| {
                let text = serde_json::to_string(&listed.record).unwrap();
                format!("{} {:?} {text}", F::SPEC.id(), listed.sequence)
            })
            .collect();
        family.sort();
        into.extend(family);
    }
    let mut all = Vec::new();
    of::<Settings>(store, &mut all);
    of::<Connections>(store, &mut all);
    // A credential's record is not written as text: its address stands for it.
    let credentials = run(store.list::<Credentials>()).unwrap();
    assert!(credentials.unreadable.is_empty());
    for listed in credentials.records {
        let who = match listed.record {
            CredentialRecord::ServiceAccountKey(key) => key.client_email,
            _ => String::from("another kind"),
        };
        all.push(format!("credentials {who}"));
    }
    of::<Session>(store, &mut all);
    of::<SavedQueries>(store, &mut all);
    of::<QueryHistory>(store, &mut all);
    of::<KnownNames>(store, &mut all);
    of::<Activity>(store, &mut all);
    of::<UndoSnapshots>(store, &mut all);
    of::<UsageHistory>(store, &mut all);
    of::<SavedViews>(store, &mut all);
    all
}

fn code<T>(result: Result<T, Error>) -> &'static str {
    result.err().expect("it is refused").code().as_str()
}

#[test]
fn setting_seals_every_record_again_under_keys_only_the_passphrase_opens() {
    covers!("SEC-130", "SEC-078", "LOC-061", "LOC-063");
    let browser = Browser::new();
    let (tab, mut store) = filled(&browser);
    let before = contents(&store);
    let old = browser.entries();
    let numbers = (store.highest("activity"), store.highest("undo_snapshots"));
    let meta = store.meta_generation();
    let batches = browser.kv.committed();

    run(store.set_passphrase(secret(PASS))).unwrap();

    assert_eq!(browser.kv.committed(), batches + 1, "one batch");
    assert_eq!(tab.state(), VaultState::Unlocked);
    assert_eq!(contents(&store), before);
    assert_eq!(store.meta_generation(), meta + 1);
    assert_eq!(
        (store.highest("activity"), store.highest("undo_snapshots")),
        numbers
    );
    // No record is as it was, and none is left beside its new form.
    let new = browser.entries();
    assert_eq!(new.len(), old.len());
    assert!(new.iter().all(|entry| !old.contains(entry)));
    // A key for every family this build knows, also the one with no record (SEC-078).
    let names = tab.keys.names(false);
    for spec in FAMILIES {
        let generation = store.current(spec.id()).map_or(1, |live| live.generation);
        let name = format!("family/{}/g{generation}", spec.id());
        assert!(names.contains(&name), "{name}");
    }
    assert_eq!(names.len(), FAMILIES.len() + 3, "index, meta, passphrase");
    // The tab goes on under the new keys, and gives no number twice.
    write_m2_families(&mut store);
    assert_eq!(
        store.highest("activity"),
        numbers.0.map(|number| number + 1)
    );

    // A reload is locked, and opens with the passphrase alone.
    let after = contents(&store);
    let tab = browser.tab();
    assert_eq!(tab.state(), VaultState::Locked);
    assert_eq!(code(tab.unlock(OTHER)), vault::WRONG.as_str());
    tab.unlock(PASS).unwrap();
    assert_eq!(contents(&tab.open().unwrap()), after);
}

#[test]
fn a_setting_cut_short_leaves_the_old_store_and_one_committed_the_new() {
    covers!("SEC-130", "LOC-030");
    let browser = Browser::new();
    let (tab, mut store) = filled(&browser);
    let before = contents(&store);
    let stored = browser.all();
    browser.kv.cut_after(0);
    assert!(run(store.set_passphrase(secret(PASS))).is_err());
    browser.kv.restore();
    assert_eq!(browser.all(), stored);
    // The tab itself goes on as before, and so does a reload.
    assert_eq!(tab.state(), VaultState::NoPassphrase);
    assert_eq!(contents(&store), before);
    assert_eq!(contents(&browser.tab().open().unwrap()), before);
    // Another tab that takes the store over before the commit keeps it as it was.
    let tab = browser.tab();
    let mut store = tab.open().unwrap();
    let taker = browser.tab();
    let _taken = taker.open().unwrap();
    let stored = browser.all();
    assert_eq!(
        code(run(store.set_passphrase(secret(PASS)))),
        STORE_LOST.as_str()
    );
    assert_eq!(browser.all(), stored);
    // A derivation that fails changes nothing either.
    let tab = browser.tab();
    let mut store = tab.open().unwrap();
    let stored = browser.all();
    tab.keys
        .faults()
        .fail_next(FakeVault::DERIVE, vault::derivation_failed());
    assert_eq!(
        code(run(store.set_passphrase(secret(PASS)))),
        vault::DERIVATION_FAILED.as_str()
    );
    assert_eq!(
        code(run(store.set_passphrase(secret("eleven char")))),
        vault::TOO_SHORT.as_str()
    );
    assert_eq!(browser.all(), stored);
    // Cut short after the commit, the store is wholly new: the page that set it is gone.
    browser.kv.cut_after(1);
    run(store.set_passphrase(secret(PASS))).unwrap();
    browser.kv.restore();
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    assert_eq!(contents(&tab.open().unwrap()), before);
}

#[test]
fn setting_is_refused_while_the_store_is_not_clean_or_too_large_or_has_a_copy() {
    covers!("SEC-130", "LOC-015", "LOC-023", "LOC-021", "LOC-073");
    let reason = |error: Error| {
        assert_eq!(error.code(), vault::STORE_NOT_CLEAN);
        error
            .fact("reason")
            .and_then(|fact| fact.as_text().map(str::to_owned))
            .unwrap()
    };
    let refuse = |prepare: &dyn Fn(&Browser, &mut Store)| {
        let browser = Browser::new();
        let (tab, mut store) = filled(&browser);
        prepare(&browser, &mut store);
        let stored = browser.all();
        let error = run(store.set_passphrase(secret(PASS))).unwrap_err();
        assert_eq!(browser.all(), stored);
        assert_eq!(
            tab.keys.derivations(),
            0,
            "refused before anything is derived"
        );
        error
    };
    let altered = |browser: &Browser, prefix: &str| {
        let (key, mut value) = browser
            .entries()
            .into_iter()
            .find(|(key, _)| key.starts_with(prefix.as_bytes()))
            .unwrap();
        value[20] ^= 1;
        browser.kv.tamper(RECORDS, key, value);
    };
    // A record set aside.
    let error = refuse(&|browser, _| altered(browser, "saved_views/g1/"));
    assert_eq!(reason(error), "unreadable");
    // A family another build wrote: found when the store is opened.
    let browser = Browser::new();
    let (_, store) = filled(&browser);
    drop(store);
    browser
        .kv
        .tamper(RECORDS, b"later_family/g1/x".to_vec(), vec![1; 40]);
    let mut store = browser.tab().open().unwrap();
    let error = run(store.set_passphrase(secret(PASS))).unwrap_err();
    assert_eq!(reason(error), "refused");
    // A rewrite cut short.
    let error = refuse(&|browser, store| {
        browser.kv.cut_after(1);
        assert!(run(store.rewrite::<Connections>()).is_err());
        browser.kv.restore();
        assert!(store.next(CONNECTIONS.id()).is_some());
    });
    assert_eq!(reason(error), "migrating");
    // The copy kept before a migration.
    let error = refuse(&|browser, _| browser.copy());
    assert_eq!(error.code(), vault::PREMIGRATION_COPY);
    // More than 32 MiB of records.
    let error = refuse(&|browser, _| {
        let large = vec![1; 33_554_432];
        browser
            .kv
            .tamper(RECORDS, b"saved_views/g1/large".to_vec(), large);
    });
    assert_eq!(error.code(), vault::STORE_TOO_LARGE);
    // One that is set already.
    let error = {
        let browser = Browser::new();
        let (_, mut store) = filled(&browser);
        run(store.set_passphrase(secret(PASS))).unwrap();
        run(store.set_passphrase(secret(OTHER))).unwrap_err()
    };
    assert_eq!(error.code(), vault::ALREADY_SET);
}

#[test]
fn changing_wraps_the_keys_and_those_of_the_copy_again_and_leaves_the_records() {
    covers!("SEC-130", "LOC-073");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    assert_eq!(
        code(run(store.change_passphrase(secret(PASS), secret(OTHER)))),
        vault::NOT_SET.as_str()
    );
    run(store.set_passphrase(secret(PASS))).unwrap();
    browser.copy();
    let records = browser.entries();
    let stored = browser.all();
    assert_eq!(
        code(run(store.change_passphrase(secret(OTHER), secret(OTHER)))),
        vault::WRONG.as_str()
    );
    browser.kv.cut_after(0);
    assert!(run(store.change_passphrase(secret(PASS), secret(OTHER))).is_err());
    browser.kv.restore();
    assert_eq!(browser.all(), stored);

    run(store.change_passphrase(secret(PASS), secret(OTHER))).unwrap();
    assert_eq!(browser.entries(), records);
    // The tab that changed it goes on.
    write_m2_families(&mut store);
    let after = contents(&store);
    let tab = browser.tab();
    assert_eq!(code(tab.unlock(PASS)), vault::WRONG.as_str());
    tab.unlock(OTHER).unwrap();
    assert_eq!(contents(&tab.open().unwrap()), after);
}

#[test]
fn the_copy_opens_under_the_changed_passphrase_only() {
    covers!("LOC-073", "SEC-130");
    let keys = firecraft_ports::Table::new("keys");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    run(store.set_passphrase(secret(PASS))).unwrap();
    let before = contents(&store);
    browser.copy();
    run(store.change_passphrase(secret(PASS), secret(OTHER))).unwrap();
    // A browser whose store is what the copy holds.
    let restored = Browser::new();
    for table in [RECORDS, keys] {
        for (key, value) in browser.kv.backup_entries(table).unwrap() {
            restored.kv.tamper(table, key, value);
        }
    }
    let tab = restored.tab();
    assert_eq!(code(tab.unlock(PASS)), vault::WRONG.as_str());
    tab.unlock(OTHER).unwrap();
    assert_eq!(contents(&tab.open().unwrap()), before);
}

/// Saves the connection `id(1)` with its key on the device, as **Save on this device** does.
fn save_key(store: &mut Store, keeper: &Keeper) {
    save_key_of(store, keeper, 1, 9, PEM);
}

/// The same for the connection `id(at)`, with the key `pem` as the credential `id(credential)`.
fn save_key_of(store: &mut Store, keeper: &Keeper, at: u64, credential: u64, pem: &str) {
    let credential = id(credential);
    let sealed =
        run(store.save_signing_key(credential.as_str(), secret(pem), secret(PASS))).unwrap();
    let record = CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord {
        id: None,
        client_email: String::from("deploy@demo-project.iam.gserviceaccount.com"),
        project_id: String::from("demo-project"),
        key_id: None,
        sealed_key: Secret::new(SecretBytes::new(sealed.as_bytes().to_vec())),
    });
    let connection = connection_of(&id(at), Some(credential.clone()));
    run(keeper.save_on_device(store, &id(at), connection, (credential, record))).unwrap();
}

/// A browser cannot read the keys it holds (SEC-003): of two keys of one account whose files named
/// no key, it is told that they may be the same.
#[test]
fn a_key_that_may_be_saved_twice_is_told_as_that() {
    covers!("SEC-076", "SEC-007");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    run(store.set_passphrase(secret(PASS))).unwrap();
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    save_key_of(&mut store, &keeper, 1, 9, PEM);
    // Held under another name, as the browser gives each key it is handed.
    save_key_of(&mut store, &keeper, 2, 8, "another-synthetic-key-text");
    let given_up = run(keeper.given_up(&store, &id(1))).unwrap().unwrap();
    assert!(given_up.on_device && given_up.destroyed);
    assert_eq!(
        given_up.copies,
        Copies {
            same: 0,
            perhaps: 1
        }
    );
}

#[test]
fn removing_deletes_the_credentials_and_opens_the_rest_without_a_passphrase() {
    covers!("SEC-130", "SEC-076");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    run(store.set_passphrase(secret(PASS))).unwrap();
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    save_key(&mut store, &keeper);
    browser.copy();
    assert_eq!(
        code(run(store.remove_passphrase(secret(PASS)))),
        vault::PREMIGRATION_COPY.as_str()
    );
    run(store.delete_copy()).unwrap();
    let stored = browser.all();
    assert_eq!(
        code(run(store.remove_passphrase(secret(OTHER)))),
        vault::WRONG.as_str()
    );
    browser.kv.cut_after(0);
    assert!(run(store.remove_passphrase(secret(PASS))).is_err());
    browser.kv.restore();
    assert_eq!(browser.all(), stored);
    let mut kept = contents(&store);
    kept.retain(|record| !record.starts_with("credentials "));

    run(store.remove_passphrase(secret(PASS))).unwrap();
    assert_eq!(contents(&store), kept);
    let tab = browser.tab();
    assert_eq!(tab.state(), VaultState::NoPassphrase);
    let mut store = tab.open().unwrap();
    assert_eq!(contents(&store), kept);
    let names = tab.keys.names(false);
    assert!(
        names
            .iter()
            .all(|name| name != "passphrase" && !name.starts_with("signer/")),
        "{names:?}"
    );
    write_m2_families(&mut store);
}

#[test]
fn a_tab_without_the_new_keys_reads_and_writes_nothing_more() {
    covers!("SEC-130", "ARC-045");
    let browser = Browser::new();
    let (_, old) = filled(&browser);
    let mut old = old;
    let mut holder = browser.tab().open().unwrap();
    run(holder.set_passphrase(secret(PASS))).unwrap();
    let stored = browser.all();
    // Neither an empty list nor "no such record" for what is there under other keys.
    assert_eq!(code(run(old.list::<KnownNames>())), STORE_LOST.as_str());
    let first = RecordKey::Sequence(1);
    assert_eq!(code(run(old.get::<Activity>(&first))), STORE_LOST.as_str());
    assert_eq!(
        code(run(old.get::<Connections>(&id(1).record_key()))),
        vault::KEYS_CHANGED.as_str()
    );
    let change = Change::Put(id(2).record_key(), connection_of(&id(2), None));
    assert!(run(old.write::<Connections>(vec![change])).is_err());
    assert_eq!(browser.all(), stored);
}

#[test]
fn a_new_generation_asks_for_the_passphrase_and_changes_nothing_without_it() {
    covers!("SEC-078", "LOC-021", "LOC-061");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    run(store.set_passphrase(secret(PASS))).unwrap();
    drop(store);
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    let mut store = tab.open().unwrap();
    let before = contents(&store);
    let stored = browser.all();
    let required = vault::REQUIRED.as_str();
    assert_eq!(code(run(store.rewrite::<Connections>())), required);
    assert_eq!(code(run(store.replace_meta_key())), required);
    assert_eq!(browser.all(), stored);
    // Given again, each has its key.
    tab.unlock_as(PASS, true).unwrap();
    run(store.rewrite::<Connections>()).unwrap();
    run(store.replace_meta_key()).unwrap();
    assert_eq!(contents(&store), before);
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    assert_eq!(contents(&tab.open().unwrap()), before);
}

#[test]
fn a_family_with_no_record_keeps_the_key_the_unlock_made() {
    covers!("SEC-078", "LOC-067", "SEC-129");
    let browser = Browser::new();
    let tab = browser.tab();
    let mut store = tab.open().unwrap();
    run(store.set_passphrase(secret(PASS))).unwrap();
    drop(store);
    // As when a newer build adds a family: it has no key yet.
    let name = "family/activity/g1";
    tab.keys.tamper(name, None);
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    assert_eq!(tab.keys.value(name), None, "stored once the store is held");
    let store = tab.open().unwrap();
    let made = tab.keys.value(name);
    assert!(made.is_some());
    drop(store);
    // The clean-up of the next start keeps it, and the first entry asks for nothing.
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    let mut store = tab.open().unwrap();
    assert_eq!(tab.keys.value(name), made);
    write_m2_families(&mut store);
}

#[test]
fn a_saved_key_goes_after_its_record() {
    covers!("SEC-078", "LOC-067", "SEC-007");
    let browser = Browser::new();
    let (tab, mut store) = filled(&browser);
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    assert_eq!(
        code(run(store.save_signing_key(
            id(9).as_str(),
            secret(PEM),
            secret(PASS)
        ))),
        vault::NOT_SET.as_str()
    );
    run(store.set_passphrase(secret(PASS))).unwrap();
    save_key(&mut store, &keeper);
    let saved = format!("signer/{}", id(9).as_str());
    assert!(tab.keys.names(false).contains(&saved));
    // Neither the records nor the keys hold the key's text.
    let (records, kept) = browser.all();
    let holds = |bytes: &[u8]| bytes.windows(PEM.len()).any(|part| part == PEM.as_bytes());
    assert!(!records.iter().any(|(_, value)| holds(value)));
    assert!(
        !kept
            .iter()
            .flat_map(|(_, value)| value)
            .any(|value| holds(value))
    );
    // After a reload the signer holds it again, from the unlock alone.
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    let store = tab.open().unwrap();
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    let Some(CredentialRecord::ServiceAccountKey(key)) =
        run(keeper.credential(&store, &id(9))).unwrap()
    else {
        panic!("the credential is not there");
    };
    assert!(run(browser.signer.sign(&key.signing_key(), b"m")).is_ok());
    // A key without its record goes at the next start; one whose record is there stays.
    run(store.save_signing_key(id(8).as_str(), secret(PEM), secret(PASS))).unwrap();
    drop(store);
    let tab = browser.tab();
    tab.unlock(PASS).unwrap();
    let mut store = tab.open().unwrap();
    assert_eq!(
        run(tab.keys.signing_keys()).unwrap(),
        [id(9).as_str().to_owned()]
    );
    // Removing the connection takes the credential, and then its key.
    assert_eq!(
        run(keeper.remove(&mut store, &id(1))).unwrap(),
        Removal::WithCredential
    );
    assert!(run(tab.keys.signing_keys()).unwrap().is_empty());
    assert!(matches!(
        run(store.get::<Credentials>(&id(9).record_key())).unwrap(),
        Found::Missing
    ));
}

#[test]
fn a_credential_is_kept_for_the_session_unless_it_is_saved_on_the_device() {
    covers!("SEC-076");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    let record = crate::records::tests::service_account_key;
    let connection = connection_of(&id(1), Some(id(9)));
    run(keeper.save(
        &mut store,
        &id(1),
        connection.clone(),
        Some((id(9), record())),
    ))
    .unwrap();
    assert!(run(keeper.credential(&store, &id(9))).unwrap().is_some());
    assert!(run(store.list::<Credentials>()).unwrap().records.is_empty());
    assert!(store.current(CREDENTIALS.id()).is_none());
    // Saved on the device, the session's copy goes.
    run(store.set_passphrase(secret(PASS))).unwrap();
    save_key(&mut store, &keeper);
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    assert!(run(keeper.credential(&store, &id(9))).unwrap().is_some());
    // The session's own configuration saves none.
    let session = crate::keeping::families_for(CredentialHome::Session);
    let ports = Browser::new().tab().ports;
    let mut store = run(Store::open(ports, session, Fencing::Epoch)).unwrap();
    let keeper = Keeper::new(&store, CredentialHome::Session).unwrap();
    let refused = run(keeper.save_on_device(&mut store, &id(1), connection, (id(9), record())));
    assert_eq!(code(refused), NOT_SAVED_HERE.as_str());
}

#[test]
fn below_the_root_a_saved_credential_is_neither_read_nor_removed() {
    covers!("SEC-076");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    run(store.set_passphrase(secret(PASS))).unwrap();
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    save_key(&mut store, &keeper);
    run(store.put::<Connections>(id(2).record_key(), connection_of(&id(2), None))).unwrap();
    assert_eq!(
        run(keeper.saved_on_device(&store, &[id(7), id(9)])).unwrap(),
        SavedCredentials {
            named: vec![id(9)],
            others: 0,
        }
    );
    let below = Keeper::new(&store, CredentialHome::Passphrase)
        .unwrap()
        .below_root(true);
    assert!(run(below.credential(&store, &id(9))).unwrap().is_none());
    assert!(run(below.credentials(&store)).unwrap().is_empty());
    assert_eq!(
        run(below.saved_on_device(&store, &[id(9)])).unwrap(),
        SavedCredentials::default()
    );
    let not_here = vault::NOT_AT_ROOT.as_str();
    let stored = browser.all();
    // Not even a connection without a credential: what the store holds of it is not read.
    for connection in [1, 2] {
        assert_eq!(
            code(run(below.remove(&mut store, &id(connection)))),
            not_here
        );
    }
    assert_eq!(
        code(run(below.remove_credential(&mut store, &id(9)))),
        not_here
    );
    let record = crate::records::tests::service_account_key();
    let connection = connection_of(&id(2), Some(id(8)));
    let refused = run(below.save_on_device(&mut store, &id(2), connection, (id(8), record)));
    assert_eq!(code(refused), not_here);
    assert_eq!(browser.all(), stored);
    // With no saved credential a connection is removed as anywhere.
    run(keeper.remove(&mut store, &id(1))).unwrap();
    assert_eq!(
        run(below.remove(&mut store, &id(2))).unwrap(),
        Removal::ConnectionOnly
    );
}

#[test]
fn a_deletion_of_saved_data_and_of_the_copy_is_one_batch() {
    covers!("LOC-073", "ARC-024");
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    browser.copy();
    assert!(run(store.copy_size()).unwrap().is_some_and(|size| size > 0));
    let stored = browser.all();
    browser.kv.cut_after(0);
    assert_eq!(
        code(run(store.clear::<KnownNames>())),
        PREMIGRATION_NOT_REMOVED.as_str()
    );
    browser.kv.restore();
    assert_eq!(browser.all(), stored);
    assert!(run(browser.kv.has_backup()).unwrap());
    let batches = browser.kv.committed();
    assert_eq!(run(store.clear::<KnownNames>()).unwrap(), 2);
    assert_eq!(browser.kv.committed(), batches + 1);
    assert!(!run(browser.kv.has_backup()).unwrap());
    assert_eq!(run(store.copy_size()).unwrap(), None);
    // A tab that lost the store deletes neither.
    browser.copy();
    let _taken = browser.tab().open().unwrap();
    browser.copy();
    let stored = browser.all();
    assert_eq!(code(run(store.clear::<SavedViews>())), STORE_LOST.as_str());
    assert_eq!(browser.all(), stored);
    assert!(run(browser.kv.has_backup()).unwrap());
}

#[test]
fn removing_a_connection_under_a_passphrase_takes_the_copy_and_deleting_a_record_alone_leaves_it() {
    covers!("LOC-073", "CON-136", "ARC-024");
    let copied_keys = |browser: &Browser| {
        let keys = firecraft_ports::Table::new("keys");
        browser.kv.backup_entries(keys).map_or(0, |kept| kept.len())
    };
    let browser = Browser::new();
    let (_, mut store) = filled(&browser);
    run(store.put::<Connections>(id(2).record_key(), connection_of(&id(2), None))).unwrap();
    run(store.set_passphrase(secret(PASS))).unwrap();
    browser.copy();
    run(store.change_passphrase(secret(PASS), secret(OTHER))).unwrap();
    assert!(copied_keys(&browser) > 0);
    // A deletion that LOC-073 does not name.
    run(store.delete::<Connections>(id(2).record_key())).unwrap();
    assert!(copied_keys(&browser) > 0);
    let keeper = Keeper::new(&store, CredentialHome::Passphrase).unwrap();
    let batches = browser.kv.committed();
    assert_eq!(
        run(keeper.remove(&mut store, &id(1))).unwrap(),
        Removal::ConnectionOnly
    );
    assert_eq!(browser.kv.committed(), batches + 1);
    assert_eq!(copied_keys(&browser), 0);
    assert!(!run(browser.kv.has_backup()).unwrap());
}

#[test]
fn a_store_without_a_vault_refuses_each_of_the_three() {
    covers!("ARC-022", "SEC-129");
    let rig = super::Rig::new();
    let mut store = rig.open_with(&FAMILIES, Fencing::Exclusive).unwrap();
    let unsupported = vault::UNSUPPORTED.as_str();
    assert_eq!(code(run(store.set_passphrase(secret(PASS)))), unsupported);
    assert_eq!(
        code(run(store.change_passphrase(secret(PASS), secret(OTHER)))),
        unsupported
    );
    assert_eq!(
        code(run(store.remove_passphrase(secret(PASS)))),
        unsupported
    );
    // The whole operation takes no batch that is not fenced (ARC-045).
    let browser = Browser::new();
    let batch = firecraft_ports::WholeBatch {
        records: WriteBatch::new(),
        ..firecraft_ports::WholeBatch::default()
    };
    let whole = browser.kv.whole().unwrap();
    assert_eq!(
        code(run(whole.write_whole(batch))),
        BACKUP_UNFENCED.as_str()
    );
}
