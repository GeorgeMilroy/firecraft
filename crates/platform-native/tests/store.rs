//! The desktop store adapters on real files: the `KvStore` on `redb` and the instance lock, in a
//! directory of each test's own. Nothing here resolves or touches the user's real store
//! directory; the function that does is tested by its inputs (`src/paths.rs`).
//!
//! The tests that need a second process run this test binary again with a variable that names
//! the test, as `tests/routing.rs` does, and talk to it over its standard input and output. The
//! parent stops a child only by the handle it started it with.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stdout,
    reason = "test code; a failed assumption fails the test"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

use firecraft_model::{Error, Level};
use firecraft_platform_native::instance::{HELD_ELSEWHERE, LOCK_FILE, held_elsewhere};
use firecraft_platform_native::kv::{
    BACKUP_DIR, BACKUP_PARTIAL, STORE_DAMAGED, STORE_FILE, STORE_IN_USE, STORE_LOCATION_LINK,
};
use firecraft_platform_native::paths::APP_FOLDERS;
use firecraft_platform_native::{FileInstanceLock, RedbStore};
use firecraft_ports::fakes::{FakeClock, FakeLogSink};
use firecraft_ports::{
    BoxFuture, InstanceLock, KeyRange, KvEntry, KvStore, Logger, Table, WriteBatch,
};
use firecraft_testkit::kv::{Options, block_on, run};
use firecraft_testkit::{TempDir, covers};

const T: Table = Table::new("records");

/// Names the test a child process runs as.
const CHILD: &str = "FIRECRAFT_STORE_TEST_CHILD";
/// The store directory a child uses.
const CHILD_DIR: &str = "FIRECRAFT_STORE_TEST_DIR";
/// How many batches a child commits before it aborts.
const CHILD_CUT: &str = "FIRECRAFT_STORE_TEST_CUT";
/// How long, in milliseconds, a child waits after handing over one more batch before it aborts.
const CHILD_WAIT: &str = "FIRECRAFT_STORE_TEST_WAIT";

fn temp(name: &str) -> TempDir {
    TempDir::new(&format!("firecraft-store-test-{name}")).unwrap()
}

fn logger() -> (Logger, Arc<FakeLogSink>) {
    let sink = Arc::new(FakeLogSink::new());
    (
        Logger::new(sink.clone(), Arc::new(FakeClock::default())),
        sink,
    )
}

fn open(dir: &Path) -> Result<RedbStore, Error> {
    block_on(RedbStore::open(dir.to_path_buf(), logger().0))
}

fn put(store: &RedbStore, key: &str, value: &[u8]) {
    block_on(store.write(WriteBatch::new().put(T, key.as_bytes().to_vec(), value.to_vec())))
        .unwrap();
}

fn entries(store: &dyn KvStore) -> Vec<KvEntry> {
    block_on(store.scan(T, KeyRange::all(), usize::MAX)).unwrap()
}

fn in_child(test: &str) -> bool {
    std::env::var(CHILD).is_ok_and(|named| named == test)
}

/// Starts `test` of this binary again in a child process, with `variables` added to its
/// environment and its standard input and output piped to this process.
fn start_child(test: &str, variables: &[(&str, String)]) -> Child {
    #[expect(
        clippy::disallowed_methods,
        reason = "the test starts its own binary again, as a child process"
    )]
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", test, "--nocapture", "--test-threads=1"])
        .env(CHILD, test)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (name, value) in variables {
        command.env(name, value);
    }
    command.spawn().unwrap()
}

/// Makes `link` a link to the directory `target` that needs no privilege: a symbolic link on
/// Unix, a junction on Windows (which `mklink /J` makes for any user).
fn link_directory(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        #[expect(
            clippy::disallowed_methods,
            reason = "the test makes a junction with `mklink /J`, which no safe library call makes"
        )]
        let made = Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// Removes a link that [`link_directory`] made, and not what it leads to.
fn remove_directory_link(link: &Path) {
    #[cfg(unix)]
    fs::remove_file(link).unwrap();
    #[cfg(windows)]
    fs::remove_dir(link).unwrap();
}

/// Makes `link` a symbolic link to the file `target`, if this user may: always on Unix, on
/// Windows only for administrators and in developer mode.
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    made.is_ok()
}

#[test]
fn the_redb_store_passes_the_conformance_suite() {
    covers!("ARC-024", "LOC-030");
    let temp = temp("conformance");
    let mut next = 0_u32;
    let mut fresh = || -> BoxFuture<'static, Result<Box<dyn KvStore>, Error>> {
        next += 1;
        let dir = temp.path().join(format!("store-{next}"));
        Box::pin(async move {
            let store = RedbStore::open(dir, logger().0).await?;
            Ok(Box::new(store) as Box<dyn KvStore>)
        })
    };
    // A 64 MiB batch: eight times the default, and far beyond any batch the store crate builds.
    let options = Options {
        large_batch_bytes: 64 * 1024 * 1024,
    };
    let failures = block_on(run(&mut fresh, &options));
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_store_closed_cleanly_opens_again_with_everything_it_held() {
    covers!("LOC-030");
    let temp = temp("reopen");
    let dir = temp.path().join("store");
    let store = open(&dir).unwrap();
    put(&store, "a", b"1");
    put(&store, "b", b"2");
    block_on(store.write(WriteBatch::new().delete(T, b"a".to_vec()))).unwrap();
    let before = entries(&store);
    drop(store);
    let store = open(&dir).unwrap();
    assert_eq!(entries(&store), before);
    assert_eq!(before, vec![(b"b".to_vec(), b"2".to_vec())]);
    // Closing explicitly is the same as dropping, and later calls fail rather than hang.
    store.close();
    let error = block_on(store.get(T, b"b")).unwrap_err();
    assert_eq!(error.code().as_str(), "store.engine_failed");
    let store = open(&dir).unwrap();
    assert_eq!(entries(&store), before);
}

/// Writes batch `index`: five keys of its own, each holding `index`, and `n`, the number of the
/// last batch written.
fn numbered_batch(index: u8) -> WriteBatch {
    let mut batch = WriteBatch::new().put(T, b"n".to_vec(), vec![index]);
    for part in 0..5_u8 {
        batch = batch.put(
            T,
            format!("b{index:03}/{part}").into_bytes(),
            vec![index; 64 * 1024],
        );
    }
    batch
}

/// Checks that the store holds whole numbered batches 0 to `n` and nothing else, and returns how
/// many batches that is.
fn whole_batches(store: &dyn KvStore) -> usize {
    let found = entries(store);
    let Some(n) = block_on(store.get(T, b"n")).unwrap() else {
        assert!(found.is_empty(), "keys without a batch number");
        return 0;
    };
    let last = n[0];
    let mut expected: Vec<KvEntry> = vec![(b"n".to_vec(), vec![last])];
    for index in 0..=last {
        for part in 0..5_u8 {
            expected.push((
                format!("b{index:03}/{part}").into_bytes(),
                vec![index; 64 * 1024],
            ));
        }
    }
    expected.sort();
    assert_eq!(found.len(), expected.len(), "half a batch, or more");
    assert!(
        found == expected,
        "the store holds other values than its batches"
    );
    usize::from(last) + 1
}

fn write_batches(store: &RedbStore, count: u8) {
    for index in 0..count {
        block_on(store.write(numbered_batch(index))).unwrap();
    }
}

#[test]
fn a_file_cut_short_or_damaged_opens_at_a_committed_state_or_is_refused() {
    covers!("LOC-030", "ARC-004");
    let temp = temp("damaged");
    let original = temp.path().join("original");
    let store = open(&original).unwrap();
    write_batches(&store, 6);
    drop(store);
    let bytes = fs::read(original.join(STORE_FILE)).unwrap();
    let length = bytes.len();
    assert!(length > 64 * 1024);
    let mut damaged: Vec<(&str, Vec<u8>)> = Vec::new();
    for cut in [1, 512, 4096, 65_536, length / 2] {
        damaged.push(("cut short", bytes[..length - cut].to_vec()));
    }
    for tail in [16, 4096, 65_536] {
        let mut changed = bytes.clone();
        for byte in &mut changed[length - tail..] {
            *byte ^= 0x5a;
        }
        damaged.push(("its end overwritten", changed));
    }
    let mut header = bytes.clone();
    for byte in &mut header[..512] {
        *byte = 0;
    }
    damaged.push(("its header zeroed", header));
    for (index, (what, contents)) in damaged.into_iter().enumerate() {
        let dir = temp.path().join(format!("case-{index}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(STORE_FILE), &contents).unwrap();
        match open(&dir) {
            // Whatever it opens with is a state some commit left: never half a batch.
            Ok(store) => {
                let held = whole_batches(&store);
                assert!(held <= 6, "{what}: {held} batches");
            }
            Err(error) => assert!(
                ["store.damaged", "store.io_failed", "store.engine_failed"]
                    .contains(&error.code().as_str()),
                "{what}: {error:?}"
            ),
        }
    }
    // A file that is not a database at all is refused as damaged, and left as it was.
    let dir = temp.path().join("not-a-database");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(STORE_FILE), vec![b'x'; 10_000]).unwrap();
    assert_eq!(open(&dir).unwrap_err().code(), STORE_DAMAGED);
    assert_eq!(fs::read(dir.join(STORE_FILE)).unwrap(), vec![b'x'; 10_000]);
}

#[test]
fn a_process_that_aborts_between_batches_leaves_exactly_the_batches_it_committed() {
    covers!("LOC-030", "ARC-024");
    const TEST: &str =
        "a_process_that_aborts_between_batches_leaves_exactly_the_batches_it_committed";
    if in_child(TEST) {
        let dir = PathBuf::from(std::env::var_os(CHILD_DIR).unwrap());
        let cut: u8 = std::env::var(CHILD_CUT).unwrap().parse().unwrap();
        let store = open(&dir).unwrap();
        write_batches(&store, cut);
        // The future of one more batch is made, which hands the batch to the adapter's thread,
        // and the process ends while that batch may be in the middle of its commit.
        let wait: u64 = std::env::var(CHILD_WAIT).unwrap().parse().unwrap();
        let pending = store.write(numbered_batch(cut));
        if wait > 0 {
            std::thread::sleep(std::time::Duration::from_millis(wait));
        }
        drop(pending);
        std::process::abort();
    }
    let temp = temp("abort");
    for (case, (cut, wait)) in [(0_u8, 0_u64), (1, 0), (4, 0), (3, 1), (3, 5), (2, 20)]
        .into_iter()
        .enumerate()
    {
        let dir = temp.path().join(format!("case-{case}"));
        let mut child = start_child(
            TEST,
            &[
                (CHILD_DIR, dir.display().to_string()),
                (CHILD_CUT, cut.to_string()),
                (CHILD_WAIT, wait.to_string()),
            ],
        );
        drop(child.stdin.take());
        let status = child.wait().unwrap();
        assert!(!status.success(), "the child was meant to abort");
        let store = open(&dir).unwrap();
        let held = whole_batches(&store);
        // Every batch whose commit returned is there; the one in flight is there whole or not
        // at all.
        assert!(
            held == usize::from(cut) || held == usize::from(cut) + 1,
            "case {case}: {held} batches after committing {cut}"
        );
        // And the store goes on from there.
        block_on(store.write(numbered_batch(u8::try_from(held).unwrap()))).unwrap();
        assert_eq!(whole_batches(&store), held + 1);
    }
}

#[test]
fn the_copy_before_a_migration_holds_the_store_as_it_was_until_removed() {
    covers!("LOC-022");
    let temp = temp("backup");
    let dir = temp.path().join("store");
    let store = open(&dir).unwrap();
    put(&store, "k", b"before");
    block_on(store.write(WriteBatch::new().put(Table::new("other"), b"o".to_vec(), b"1".to_vec())))
        .unwrap();
    // A copy left half-written by a crash is not taken for a copy, and is replaced.
    let partial = dir.join(BACKUP_PARTIAL);
    fs::create_dir_all(&partial).unwrap();
    fs::write(partial.join(STORE_FILE), b"half").unwrap();
    assert!(!block_on(store.has_backup()).unwrap());
    block_on(store.make_backup(None)).unwrap();
    assert!(!partial.exists());
    let copy = dir.join(BACKUP_DIR);
    assert!(copy.join(STORE_FILE).is_file());
    put(&store, "k", b"after");
    put(&store, "new", b"1");
    // A second copy keeps the first: it holds the store from before the migration that made it.
    block_on(store.make_backup(None)).unwrap();
    {
        let copied = open(&copy).unwrap();
        assert_eq!(entries(&copied), vec![(b"k".to_vec(), b"before".to_vec())]);
        assert_eq!(
            block_on(copied.get(Table::new("other"), b"o")).unwrap(),
            Some(b"1".to_vec())
        );
    }
    assert_eq!(
        block_on(store.get(T, b"k")).unwrap(),
        Some(b"after".to_vec())
    );
    block_on(store.remove_backup(None)).unwrap();
    assert!(!copy.exists());
    assert!(!partial.exists());
    assert!(!block_on(store.has_backup()).unwrap());
    // The store directory holds the store and nothing else of ours.
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, [STORE_FILE]);
}

#[test]
fn a_second_open_of_the_same_store_is_refused_as_in_use() {
    covers!("ARC-045", "LOC-031");
    let temp = temp("in-use");
    let dir = temp.path().join("store");
    let store = open(&dir).unwrap();
    let error = open(&dir).unwrap_err();
    assert_eq!(error.code(), STORE_IN_USE);
    drop(store);
    open(&dir).unwrap();
}

#[test]
fn the_instance_lock_admits_one_holder_at_a_time() {
    covers!("ARC-045", "LOC-031");
    let temp = temp("lock");
    let dir = temp.path().join("store");
    let lock = FileInstanceLock::new(dir.clone(), logger().0);
    let other = FileInstanceLock::new(dir.clone(), logger().0);
    let guard = block_on(lock.try_acquire())
        .unwrap()
        .expect("the first holder");
    assert!(dir.join(LOCK_FILE).is_file());
    assert!(block_on(other.try_acquire()).unwrap().is_none());
    assert!(block_on(lock.try_acquire()).unwrap().is_none());
    drop(guard);
    let guard = block_on(other.try_acquire()).unwrap();
    assert!(guard.is_some());
    assert_eq!(held_elsewhere().code(), HELD_ELSEWHERE);
}

/// Waits until `path` exists, for at most a minute.
fn wait_for(path: &Path) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < deadline {
        if path.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

#[test]
fn a_second_process_is_refused_until_the_first_ends_however_it_ends() {
    covers!("ARC-045", "LOC-031");
    const TEST: &str = "a_second_process_is_refused_until_the_first_ends_however_it_ends";
    // The two processes signal each other with files beside the store: the test harness may
    // hold a child's standard output back.
    if in_child(TEST) {
        let dir = PathBuf::from(std::env::var_os(CHILD_DIR).unwrap());
        let lock = FileInstanceLock::new(dir.join("store"), logger().0);
        let guard = block_on(lock.try_acquire()).unwrap().expect("the lock");
        let store = open(&dir.join("store")).unwrap();
        fs::write(dir.join("held"), b"").unwrap();
        assert!(
            wait_for(&dir.join("end")),
            "the parent never said how to end"
        );
        if fs::read(dir.join("end")).unwrap() == b"abort" {
            std::process::abort();
        }
        drop(store);
        drop(guard);
        return;
    }
    let temp = temp("two-processes");
    for ending in ["exit", "abort"] {
        let dir = temp.path().join(ending);
        fs::create_dir_all(&dir).unwrap();
        let store_dir = dir.join("store");
        let mut child = start_child(TEST, &[(CHILD_DIR, dir.display().to_string())]);
        drop(child.stdin.take());
        if !wait_for(&dir.join("held")) {
            // Stopped by the handle this test started it with, never by a listing.
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child did not take the store");
        }
        // While the child holds the store, this process gets neither the lock nor the file.
        let lock = FileInstanceLock::new(store_dir.clone(), logger().0);
        assert!(block_on(lock.try_acquire()).unwrap().is_none());
        assert_eq!(open(&store_dir).unwrap_err().code(), STORE_IN_USE);
        fs::write(dir.join("end"), ending).unwrap();
        let status = child.wait().unwrap();
        assert_eq!(status.success(), ending == "exit", "{status:?}");
        // However it ended, the system released both.
        let guard = block_on(lock.try_acquire()).unwrap();
        assert!(
            guard.is_some(),
            "the lock outlived the process that ended by {ending}"
        );
        open(&store_dir).unwrap();
    }
}

#[test]
fn a_link_where_the_store_keeps_its_files_is_refused_not_followed() {
    covers!("LOC-005", "LOC-007");
    let temp = temp("links");
    let target = temp.path().join("elsewhere");
    fs::create_dir_all(&target).unwrap();
    // The store directory itself.
    let dir = temp.path().join("store");
    link_directory(&target, &dir);
    assert_eq!(open(&dir).unwrap_err().code(), STORE_LOCATION_LINK);
    let lock = FileInstanceLock::new(dir.clone(), logger().0);
    assert_eq!(
        block_on(lock.try_acquire()).err().unwrap().code(),
        STORE_LOCATION_LINK
    );
    assert_eq!(
        fs::read_dir(&target).unwrap().count(),
        0,
        "nothing written there"
    );
    // The copy's directories.
    let dir = temp.path().join("real");
    let store = open(&dir).unwrap();
    put(&store, "k", b"v");
    link_directory(&target, &dir.join(BACKUP_PARTIAL));
    assert_eq!(
        block_on(store.make_backup(None)).unwrap_err().code(),
        STORE_LOCATION_LINK
    );
    assert_eq!(
        fs::read_dir(&target).unwrap().count(),
        0,
        "nothing written there"
    );
    link_directory(&target, &dir.join(BACKUP_DIR));
    assert_eq!(
        block_on(store.has_backup()).unwrap_err().code(),
        STORE_LOCATION_LINK
    );
    assert_eq!(
        block_on(store.remove_backup(None)).unwrap_err().code(),
        STORE_LOCATION_LINK
    );
    assert!(target.is_dir(), "the link's target was not removed");
    drop(store);
    // The database file and the lock file, where this user may make a file link.
    let victim = target.join("victim");
    fs::write(&victim, b"keep").unwrap();
    let files = temp.path().join("files");
    fs::create_dir_all(&files).unwrap();
    if link_file(&victim, &files.join(STORE_FILE)) {
        assert_eq!(open(&files).unwrap_err().code(), STORE_LOCATION_LINK);
    }
    if link_file(&victim, &files.join(LOCK_FILE)) {
        let lock = FileInstanceLock::new(files.clone(), logger().0);
        assert_eq!(
            block_on(lock.try_acquire()).err().unwrap().code(),
            STORE_LOCATION_LINK
        );
    }
    // A hard link needs no privilege anywhere; it is refused where the link count can be read.
    let hard = temp.path().join("hard");
    fs::create_dir_all(&hard).unwrap();
    fs::hard_link(&victim, hard.join(STORE_FILE)).unwrap();
    let opened = open(&hard);
    if cfg!(unix) {
        assert_eq!(opened.unwrap_err().code(), STORE_LOCATION_LINK);
    }
    assert_eq!(fs::read(&victim).unwrap(), b"keep");
}

/// FireCraft's own folder may not be a link, also where it leads to saved data that was moved: that
/// is left as it is, and opens again once the folder itself is in the link's place. A link further
/// up is the user's own and is followed.
#[test]
fn a_link_at_the_apps_own_folder_is_refused_and_one_above_it_is_followed() {
    covers!("LOC-005", "LOC-007");
    for name in APP_FOLDERS {
        let temp = temp("app-folder");
        let moved = temp.path().join("moved");
        let store = open(&moved.join("store")).unwrap();
        put(&store, "k", b"v");
        drop(store);
        let user = temp.path().join("user");
        fs::create_dir_all(&user).unwrap();
        let own = user.join(name);
        link_directory(&moved, &own);
        for dir in [own.join("store"), own.join("not-there-yet")] {
            assert_eq!(open(&dir).unwrap_err().code(), STORE_LOCATION_LINK);
            let lock = FileInstanceLock::new(dir, logger().0);
            assert_eq!(
                block_on(lock.try_acquire()).err().unwrap().code(),
                STORE_LOCATION_LINK
            );
        }
        assert!(!moved.join("not-there-yet").exists(), "made nothing there");
        assert!(!moved.join("store").join(LOCK_FILE).exists());

        // A link above the folder. Then the moved folder in the place of the link to it.
        let above = temp.path().join("above");
        link_directory(&user, &above);
        remove_directory_link(&own);
        fs::rename(&moved, &own).unwrap();
        let store = open(&above.join(name).join("store")).unwrap();
        assert_eq!(entries(&store), [(b"k".to_vec(), b"v".to_vec())]);
    }
}

/// Windows: see the next test.
#[test]
fn on_unix_the_store_is_private_and_a_wider_mode_is_narrowed_and_logged() {
    covers!("LOC-007");
    let temp = temp("modes");
    let dir = temp.path().join("store");
    let (logger, sink) = logger();
    let store = block_on(RedbStore::open(dir.clone(), logger.clone())).unwrap();
    block_on(store.make_backup(None)).unwrap();
    let lock = FileInstanceLock::new(dir.clone(), logger.clone());
    let guard = block_on(lock.try_acquire()).unwrap();
    assert!(guard.is_some());
    // Nothing was narrowed in a store created here.
    assert!(sink.records().is_empty(), "{:?}", sink.records());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(STORE_FILE)), 0o600);
        assert_eq!(mode(&dir.join(LOCK_FILE)), 0o600);
        assert_eq!(mode(&dir.join(BACKUP_DIR)), 0o700);
        assert_eq!(mode(&dir.join(BACKUP_DIR).join(STORE_FILE)), 0o600);
        drop(guard);
        drop(store);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(dir.join(STORE_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        let store = block_on(RedbStore::open(dir.clone(), logger)).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join(STORE_FILE)), 0o600);
        let records = sink.records();
        assert_eq!(records.len(), 2, "{records:?}");
        assert!(records.iter().all(|record| record.level() == Level::Warn));
        drop(store);
    }
    #[cfg(not(unix))]
    drop((guard, store, Level::Warn));
}

/// LOC-007 on Windows: the store directory inherits its access list and FireCraft adds no entry,
/// so no entry may grant `Everyone`, `Users` or `Authenticated Users` anything. The directory is
/// made under the system's temporary directory, which on Windows is inside the user's local
/// application data folder by default; the user's real store directory is not read.
#[test]
fn on_windows_no_entry_of_the_store_directory_admits_everyone_or_all_users() {
    covers!("LOC-007");
    if !cfg!(windows) {
        return;
    }
    let temp = temp("acl");
    let dir = temp.path().join("store");
    let store = open(&dir).unwrap();
    drop(store);
    let saved = temp.path().join("acl.txt");
    let icacls = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("icacls.exe");
    #[expect(
        clippy::disallowed_methods,
        reason = "the test reads the store's access control list with the system's `icacls`"
    )]
    let output = Command::new(icacls)
        .arg(&dir)
        .arg("/save")
        .arg(&saved)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    // The saved list is UTF-16 text: the name, then the list in the security descriptor language.
    let raw = fs::read(&saved).unwrap();
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16(&units).unwrap();
    let descriptor = text.lines().nth(1).unwrap();
    let aces: Vec<&str> = descriptor
        .split('(')
        .skip(1)
        .map(|ace| ace.trim_end_matches(')'))
        .collect();
    assert!(!aces.is_empty(), "{descriptor}");
    // Everyone, Users and Authenticated Users, by alias and by identifier.
    let forbidden = ["WD", "BU", "AU", "S-1-1-0", "S-1-5-32-545", "S-1-5-11"];
    for ace in aces {
        let fields: Vec<&str> = ace.split(';').collect();
        let allows = fields
            .first()
            .is_some_and(|kind| kind.starts_with('A') || kind.starts_with("XA"));
        let trustee = fields.last().copied().unwrap_or_default();
        assert!(
            !(allows && forbidden.contains(&trustee)),
            "an entry admits {trustee}: {descriptor}"
        );
    }
}

/// The copy's file is opened as the store's own file is, wherever the adapter first meets an
/// existing copy (LOC-007): something there that is not a plain file is refused rather than taken
/// for a copy. This part runs on every system; the narrowing itself is Unix's (next test).
#[test]
fn an_existing_copy_is_opened_as_the_stores_own_files_are() {
    covers!("LOC-007", "LOC-022");
    let temp = temp("copy-opened");
    let dir = temp.path().join("store");
    let store = open(&dir).unwrap();
    block_on(store.make_backup(None)).unwrap();
    assert!(block_on(store.has_backup()).unwrap());
    let file = dir.join(BACKUP_DIR).join(STORE_FILE);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(block_on(store.has_backup()).is_err());
    assert!(block_on(store.make_backup(None)).is_err());
    assert!(block_on(store.remove_backup(None)).is_err());
    assert!(file.is_dir(), "nothing was removed or replaced");
}

/// LOC-007 for the copy and the lock file, on macOS and Linux: a mode found wider is narrowed
/// where the adapter first meets it, and each narrowing is logged.
#[test]
fn on_unix_a_wider_copy_or_lock_file_is_narrowed_and_logged() {
    covers!("LOC-007");
    // Windows: see `on_windows_no_entry_of_the_store_directory_admits_everyone_or_all_users`.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let temp = temp("copy-modes");
        let dir = temp.path().join("store");
        let (logger, sink) = logger();
        let store = block_on(RedbStore::open(dir.clone(), logger.clone())).unwrap();
        block_on(store.make_backup(None)).unwrap();
        let lock = FileInstanceLock::new(dir.clone(), logger);
        drop(block_on(lock.try_acquire()).unwrap());
        assert!(sink.records().is_empty(), "{:?}", sink.records());
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let copy = dir.join(BACKUP_DIR);
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(copy.join(STORE_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(dir.join(LOCK_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        assert!(block_on(store.has_backup()).unwrap());
        assert_eq!(mode(&copy), 0o700);
        assert_eq!(mode(&copy.join(STORE_FILE)), 0o600);
        assert_eq!(sink.records().len(), 2, "{:?}", sink.records());
        let guard = block_on(lock.try_acquire()).unwrap();
        assert!(guard.is_some());
        assert_eq!(mode(&dir.join(LOCK_FILE)), 0o600);
        let records = sink.records();
        assert_eq!(records.len(), 3, "{records:?}");
        assert!(records.iter().all(|record| record.level() == Level::Warn));
    }
}
