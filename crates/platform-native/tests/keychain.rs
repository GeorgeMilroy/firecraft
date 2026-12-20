//! Contract tests of the vault against the operating system's real keychain (LOC-017, SEC-002,
//! LOC-062, ADR-0014).
//!
//! Every test here is `#[ignore]`d and the `ci` profile leaves this binary out: the tests run
//! only in the `keychain` row of `cargo xtask ci` (under `--strict`, which the workflows use on
//! Windows, macOS and Linux, or as `cargo xtask keychain`), with nextest's `keychain` profile and
//! `--no-capture`, so that what each system answered is in the job's output. The binary needs the
//! test-only feature `keychain-test`, whose items live under the service
//! `io.github.georgemilroy.firecraft.test.<random>`; each test draws its own suffix, never touches
//! another item, and deletes its item in a guard that runs when the test fails too.
//!
//! Lines that begin with `KC-` report what the system answered where the knowledge register
//! holds an entry that is Inferred or Open (KC-358, KC-327, KC-093), so that the first runs
//! settle them.

#![allow(
    clippy::unwrap_used,
    clippy::print_stdout,
    clippy::arithmetic_side_effects,
    clippy::string_slice,
    reason = "test code; a failed assumption fails the test, the output is the record, and the \
              slices are of hexadecimal ASCII"
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use firecraft_platform_native::OsRandom;
use firecraft_platform_native::vault::{DesktopKeyProtector, Fault, Keychain, SystemKeychain};
use firecraft_ports::keys::NO_SUCH_KEY;
use firecraft_ports::{DeviceKeyState, KeyFamily, KeyId, KeyProtector, Random};
use firecraft_testkit::covers;

/// The variable through which the first process names its item to the second: only the random
/// suffix, under the test prefix that the feature fixes.
const SUFFIX_VARIABLE: &str = "FIRECRAFT_KEYCHAIN_TEST_SUFFIX";
/// The variable through which the first process hands the second a record it sealed.
const SEALED_VARIABLE: &str = "FIRECRAFT_KEYCHAIN_TEST_SEALED";
/// What the second process prints when it opened the record.
const OPENED: &str = "the second process opened the record";

const FAMILY: KeyFamily = KeyFamily::new("settings");
const KEY: KeyId = KeyId::Family {
    family: FAMILY,
    generation: 1,
};
const NONCE: [u8; 12] = [7; 12];
const PLAINTEXT: &[u8] = b"sealed by the first process";

/// A fresh suffix for one test's item.
fn suffix() -> String {
    let mut bytes = [0_u8; 8];
    OsRandom.fill(&mut bytes).unwrap();
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Deletes the test's item when dropped, also when the test fails.
struct Cleanup(SystemKeychain);

impl Drop for Cleanup {
    fn drop(&mut self) {
        match self.0.delete() {
            Ok(()) => println!("cleanup: the test item was deleted"),
            Err(Fault::Absent) => println!("cleanup: no test item was left"),
            Err(fault) => println!("cleanup: the test item could not be deleted: {fault:?}"),
        }
    }
}

fn wait<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

fn protector(suffix: &str) -> DesktopKeyProtector<SystemKeychain> {
    DesktopKeyProtector::new(
        SystemKeychain::for_test(suffix).unwrap(),
        Arc::new(OsRandom),
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn system() -> &'static str {
    std::env::consts::OS
}

#[test]
#[ignore = "touches the operating system's keychain: run by the keychain row of cargo xtask ci"]
fn the_item_is_created_read_back_used_by_a_second_process_and_deleted() {
    covers!(E: "LOC-017");
    let suffix = suffix();
    let _cleanup = Cleanup(SystemKeychain::for_test(&suffix).unwrap());
    let keys = protector(&suffix);

    // Read when absent: "absent", not an error, and nothing is created by reading.
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
    let raw = SystemKeychain::for_test(&suffix).unwrap();
    assert!(matches!(raw.read(), Err(Fault::Absent)));
    assert_eq!(
        wait(keys.keyed_hash(FAMILY, b"x")).unwrap_err().code(),
        NO_SUCH_KEY
    );
    assert!(
        matches!(raw.read(), Err(Fault::Absent)),
        "reading created an item"
    );

    // Create: written, then read back by the same process before `create` returns.
    let started = Instant::now();
    wait(keys.create()).unwrap();
    println!(
        "KC-358 ({}): the process that wrote the item read it back in {} ms; a prompt would \
         have held the call until the 30-second limit",
        system(),
        started.elapsed().as_millis()
    );
    assert_eq!(raw.read().unwrap().len(), 32);
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Ready);
    let sealed = wait(keys.seal(KEY, NONCE, PLAINTEXT, b"contract")).unwrap();

    // A new protector in the same process reads the item again, as the next start would.
    let again = protector(&suffix);
    let opened = wait(again.open(KEY, NONCE, &sealed, b"contract")).unwrap();
    assert_eq!(opened.expose(), PLAINTEXT);
    // Creating over the item is refused, and the item is unchanged.
    assert!(wait(again.create()).is_err());
    assert_eq!(
        wait(again.open(KEY, NONCE, &sealed, b"contract"))
            .unwrap()
            .expose(),
        PLAINTEXT
    );

    // A second process of the same binary reads the item and opens the record.
    let started = Instant::now();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "a_second_process_opens_the_record_of_the_first",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env(SUFFIX_VARIABLE, &suffix)
        .env(SEALED_VARIABLE, hex(&sealed))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let read = output.status.success() && stdout.contains(OPENED);
    println!(
        "KC-327 / KC-093 ({}): a second process of the same binary {} the item ({} ms)",
        system(),
        if read { "read" } else { "could not read" },
        started.elapsed().as_millis()
    );
    assert!(read, "the second process failed:\n{stdout}");

    // Delete, then delete when absent.
    wait(keys.erase()).unwrap();
    assert!(matches!(raw.read(), Err(Fault::Absent)));
    assert_eq!(wait(keys.state()).unwrap(), DeviceKeyState::Absent);
    wait(keys.erase()).unwrap();
    assert!(matches!(raw.delete(), Err(Fault::Absent)));
}

/// The second process of the test above. Run on its own, without the variables, it does nothing.
#[test]
#[ignore = "touches the operating system's keychain: run by the keychain row of cargo xtask ci"]
fn a_second_process_opens_the_record_of_the_first() {
    covers!(E: "LOC-017");
    let (Ok(suffix), Ok(sealed)) = (
        std::env::var(SUFFIX_VARIABLE),
        std::env::var(SEALED_VARIABLE),
    ) else {
        println!("not started by the first process: nothing to read");
        return;
    };
    let keys = protector(&suffix);
    let started = Instant::now();
    let state = wait(keys.state());
    println!(
        "the second process read the item's state in {} ms: {state:?}",
        started.elapsed().as_millis()
    );
    assert_eq!(state.unwrap(), DeviceKeyState::Ready);
    let opened = wait(keys.open(KEY, NONCE, &unhex(&sealed), b"contract")).unwrap();
    assert_eq!(opened.expose(), PLAINTEXT);
    println!("{OPENED}");
}

#[test]
#[ignore = "touches the operating system's keychain: run by the keychain row of cargo xtask ci"]
fn the_item_stays_on_this_device() {
    // Windows: Credential Manager's persistence attribute, read back after the write, is
    // local-machine, never the default that roams with the profile (KC-092, KC-327). macOS: the
    // item is found through the file-based keychain of the user's login, which iCloud Keychain
    // never synchronizes (KC-330, KC-331).
    covers!(E: "LOC-017");
    let suffix = suffix();
    let _cleanup = Cleanup(SystemKeychain::for_test(&suffix).unwrap());
    let keys = protector(&suffix);
    wait(keys.create()).unwrap();
    let item = SystemKeychain::for_test(&suffix).unwrap();
    let persistence = item.persistence();
    let login = item.in_login_keychain();
    println!(
        "{}: persistence attribute {persistence:?}, found through the login keychain {login:?}",
        system()
    );
    if cfg!(target_os = "windows") {
        assert_eq!(persistence.as_deref(), Some("Local"));
    }
    if cfg!(target_os = "macos") {
        assert_eq!(login, Some(true));
    }
}

#[test]
#[ignore = "touches the operating system's keychain: run by the keychain row of cargo xtask ci"]
fn a_test_build_never_names_the_apps_item() {
    // The app's service is a constant; a test build's item is always under the test prefix
    // (LOC-017), whatever suffix a test gives, and no other suffix is accepted.
    covers!(E: "LOC-017");
    assert!(SystemKeychain::for_test("").is_err());
    assert!(SystemKeychain::for_test("../x").is_err());
    assert!(SystemKeychain::for_test("ABC").is_err());
    let limit = firecraft_platform_native::vault::KEYCHAIN_TIME_LIMIT;
    assert_eq!(limit, Duration::from_secs(30));
}
