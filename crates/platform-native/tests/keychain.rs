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
//!
//! One test uses the two shipped programs, `firecraft` and `firecraft-cli`, built with their
//! test-only feature `keychain-test` into the same target folder as this binary (the keychain
//! row of `cargo xtask ci` builds them before it runs these tests): it writes an item with one
//! and reads it with the other, through their hidden argument `--keychain-test-item`.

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
use firecraft_platform_native::vault::{
    DesktopKeyProtector, Fault, KEYCHAIN_TIME_LIMIT, Keychain, SystemKeychain, test_item,
};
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
    covers!(C: "LOC-017");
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
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts its own binary again, as a second process reading the item"
    )]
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
    covers!(C: "LOC-017");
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
    covers!(C: "LOC-017");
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
    // The value read back, in a line of the register's form, so that the row's public notice
    // shows it and not only that the test passed.
    if cfg!(target_os = "windows") {
        println!(
            "KC-327 ({}): the item's persistence attribute, read back from Credential Manager: \
             {}",
            system(),
            persistence.as_deref().unwrap_or("none")
        );
    }
    if cfg!(target_os = "windows") {
        assert_eq!(persistence.as_deref(), Some("Local"));
    }
    if cfg!(target_os = "macos") {
        assert_eq!(login, Some(true));
    }
}

/// One of the two shipped programs, built with `keychain-test` into the target folder this binary
/// runs from.
#[derive(Clone, Copy)]
struct Program {
    /// The file name without the system's suffix.
    name: &'static str,
    /// What the lines call it.
    called: &'static str,
}

const APP: Program = Program {
    name: "firecraft",
    called: "desktop app",
};

const CLI: Program = Program {
    name: "firecraft-cli",
    called: "CLI",
};

/// How long a program may take for one call. Past it, it is ended and the call counts as one
/// that did not end: on macOS, a system that asks for permission waits for an answer nobody on
/// a runner gives.
fn program_limit() -> Duration {
    KEYCHAIN_TIME_LIMIT + Duration::from_secs(15)
}

/// How long the other program's read of an item may take, a limit of this test's own: on macOS
/// 15 s, since there the system asks for permission and nobody on a runner answers (KC-561), so
/// that the two directions cost 30 s and not 90 s; elsewhere [`program_limit`]. The vault's own
/// limit in the program, [`KEYCHAIN_TIME_LIMIT`], is unchanged.
fn reader_limit() -> Duration {
    if cfg!(target_os = "macos") {
        Duration::from_secs(15)
    } else {
        program_limit()
    }
}

/// The file named `file` in the nearest folder above `below` that holds one.
fn nearest_above(below: &std::path::Path, file: &str) -> Option<std::path::PathBuf> {
    below
        .ancestors()
        .skip(1)
        .map(|folder| folder.join(file))
        .find(|path| path.is_file())
}

impl Program {
    /// The program's file, `target/<profile>/<name>`. Cargo puts this binary some folders below
    /// that one, and how many depends on the layout of its build folder, so the program is taken
    /// from the nearest folder above this binary that holds it.
    fn path(self) -> std::path::PathBuf {
        let here = std::env::current_exe().unwrap();
        let file = format!("{}{}", self.name, std::env::consts::EXE_SUFFIX);
        let found = nearest_above(&here, &file);
        assert!(
            found.is_some(),
            "no folder above {} holds {file}: build it with `cargo build --locked -p firecraft \
             -p firecraft-cli --features keychain-test`, as the keychain row of cargo xtask ci does",
            here.display()
        );
        found.unwrap()
    }

    /// Runs the hidden command with `words` and returns its exit code, or `None` when it did not
    /// end within [`program_limit`] and was ended; and how long it took.
    fn item(self, words: &[&str]) -> (Option<i32>, Duration) {
        self.item_within(words, program_limit())
    }

    /// Runs the hidden command with `words` as [`Program::item`] does, ended past `limit`.
    fn item_within(self, words: &[&str], limit: Duration) -> (Option<i32>, Duration) {
        let started = Instant::now();
        #[expect(
            clippy::disallowed_methods,
            reason = "the test runs the item program, to use the item from another process"
        )]
        let mut child = std::process::Command::new(self.path())
            .arg(test_item::ARGUMENT)
            .args(words)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return (status.code(), started.elapsed());
            }
            if started.elapsed() > limit {
                // The child this test started, by its own handle.
                let _ = child.kill();
                let _ = child.wait();
                return (None, started.elapsed());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// What an exit code of the hidden command means, for the lines and the failure messages.
fn meaning(code: Option<i32>) -> String {
    meaning_within(code, program_limit())
}

/// What an exit code of a call ended past `limit` means.
fn meaning_within(code: Option<i32>, limit: Duration) -> String {
    let code = code.and_then(|code| u8::try_from(code).ok());
    match code {
        Some(test_item::DONE) => String::from("done"),
        Some(test_item::ABSENT) => String::from("the keychain has no such item"),
        Some(test_item::OTHER_BYTES) => String::from("the item holds other bytes"),
        Some(test_item::DENIED) => String::from(
            "the system refused access: it asked for permission, or refused without asking",
        ),
        Some(test_item::FAILED) => String::from("the keychain failed"),
        Some(test_item::USAGE) => String::from(
            "the program refused the argument: was it built with the keychain-test feature?",
        ),
        Some(other) => format!("exit code {other}"),
        None => format!(
            "the call did not end within {} s and was ended: the system is most likely asking \
             for permission, which nobody answers here",
            limit.as_secs()
        ),
    }
}

/// Deletes the test's item with the program that wrote it, when dropped, also when the test
/// fails. The writer is on the item's access list, so on macOS it deletes without a prompt.
struct ProgramCleanup {
    writer: Program,
    suffix: String,
}

impl Drop for ProgramCleanup {
    fn drop(&mut self) {
        let (code, _) = self.writer.item(&[&self.suffix, "delete"]);
        println!(
            "cleanup by the {}: {}",
            self.writer.called,
            match code.and_then(|code| u8::try_from(code).ok()) {
                Some(test_item::DONE) => String::from("the test item was deleted"),
                Some(test_item::ABSENT) => String::from("no test item was left"),
                _ => format!("the test item could not be deleted: {}", meaning(code)),
            }
        );
    }
}

/// The desktop app and the CLI use one item (LOC-017, KC-327, KC-093): an item written by one
/// of the two shipped programs is read by the other, in both directions, each with an item of
/// its own that its writer deletes at the end whatever happened. A read that does not end within
/// the limit is ended, and the line says that the system asked or that the read did not end.
///
/// What is judged where:
/// - Everywhere, each program writes its item and reads it back, and a failure of either fails
///   the test; the writer then deletes its item in a guard, whose line says whether it did.
/// - On Windows and Linux, the other program's read is judged too: it must read the item.
/// - On macOS, the other program's read is recorded in the `KC-327 / KC-093` line and not
///   judged, and the test goes on to the second direction. There the system asks for permission
///   when a program other than the one that created an item of the file-based keychain reads
///   it, which LOC-017 allows once, and nobody answers on a runner (KC-561), so the read cannot
///   end unattended. The wait for it is shortened to 15 s ([`reader_limit`]).
#[test]
#[ignore = "touches the operating system's keychain: run by the keychain row of cargo xtask ci"]
fn the_desktop_app_and_the_cli_use_one_item() {
    covers!(C: "LOC-017");
    let mut secret = [0_u8; 32];
    OsRandom.fill(&mut secret).unwrap();
    let secret = hex(&secret);
    for (writer, reader) in [(APP, CLI), (CLI, APP)] {
        let suffix = suffix();
        let _cleanup = ProgramCleanup {
            writer,
            suffix: suffix.clone(),
        };
        let (wrote, _) = writer.item(&[&suffix, "write", &secret]);
        assert_eq!(
            wrote,
            Some(i32::from(test_item::DONE)),
            "the {} could not write the item: {}",
            writer.called,
            meaning(wrote)
        );
        // The writer reads its own item back first, so that a failure of the reader below is
        // the reader's.
        let (own, _) = writer.item(&[&suffix, "read", &secret]);
        assert_eq!(
            own,
            Some(i32::from(test_item::DONE)),
            "the {} could not read back what it wrote: {}",
            writer.called,
            meaning(own)
        );
        let limit = reader_limit();
        let (read, took) = reader.item_within(&[&suffix, "read", &secret], limit);
        let read_it = read == Some(i32::from(test_item::DONE));
        println!(
            "KC-327 / KC-093 ({}): the {} {} the item the {} wrote ({} ms){}",
            system(),
            reader.called,
            if read_it { "read" } else { "could not read" },
            writer.called,
            took.as_millis(),
            if read_it {
                String::new()
            } else {
                format!(": {}", meaning_within(read, limit))
            }
        );
        // On macOS the line above is the record, and the read is not judged (see above).
        if !cfg!(target_os = "macos") {
            assert!(
                read_it,
                "the {} could not read the item the {} wrote: {}",
                reader.called,
                writer.called,
                meaning_within(read, limit)
            );
        }
    }
}

#[test]
#[ignore = "touches the operating system's keychain: run by the keychain row of cargo xtask ci"]
fn a_test_build_never_names_the_apps_item() {
    // The app's service is a constant; a test build's item is always under the test prefix
    // (LOC-017), whatever suffix a test gives, and no other suffix is accepted.
    covers!(C: "LOC-017");
    assert!(SystemKeychain::for_test("").is_err());
    assert!(SystemKeychain::for_test("../x").is_err());
    assert!(SystemKeychain::for_test("ABC").is_err());
    let limit = firecraft_platform_native::vault::KEYCHAIN_TIME_LIMIT;
    assert_eq!(limit, Duration::from_secs(30));
}
