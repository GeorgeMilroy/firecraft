//! The desktop adapter of `HubLocators`: the hub locator files of the system's temporary
//! directory (KC-019, CON-030).
//!
//! The directory is the one the Firebase CLI writes to, which is what Node names as
//! `os.tmpdir()` (KC-406): on Windows the first of `TEMP` and `TMP` that is set, else `temp`
//! under the Windows directory; elsewhere the first of `TMPDIR`, `TMP` and `TEMP`, else `/tmp`.
//! The standard library orders them otherwise (on Windows `TMP` first, on macOS a per-user
//! directory when `TMPDIR` is not set), so its answer is used only when the CLI's rule gives no
//! absolute path. The variables are this process's own: a CLI started from an environment that
//! names another directory writes where this adapter does not look. No caller can name a
//! directory: only a test build may, through [`NativeHubLocators::in_directory`].
//!
//! An entry is used only when its name has the locator form, when it is a regular file as seen
//! without following a link, and when it is no longer than the port's limit. On macOS and Linux
//! it must also belong to the account this process runs as: in a temporary directory that every
//! account shares, another account's files are skipped before they are counted, so that they can
//! neither pose as the user's emulators nor push the user's own files past the limit of files
//! (T18). The file opened is then checked to be the file that was looked at: on macOS and Linux by
//! its device and inode, after opening without following a link and without waiting
//! (`O_NOFOLLOW | O_NONBLOCK`), so that a FIFO put in the file's place cannot hold the reading
//! thread; on Windows by opening a link as the link itself, never what it points to. At most the
//! limit's bytes are read, whatever the size said. The work runs on a thread of its own, because
//! listing a temporary directory that holds many files takes a while.

use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::time::SystemTime;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::BoxFuture;
use firecraft_ports::locators::{
    HubLocators, LocatorFile, MAX_LOCATOR_BYTES, MAX_LOCATOR_FILES, locator_project,
};

/// Reads the hub locator files of the system's temporary directory.
#[derive(Clone, Debug)]
pub struct NativeHubLocators {
    directory: PathBuf,
}

impl NativeHubLocators {
    /// The adapter over the system's temporary directory.
    #[must_use]
    pub fn system() -> Self {
        Self {
            directory: cli_temporary_directory(cfg!(windows), |name| std::env::var_os(name))
                .unwrap_or_else(std::env::temp_dir),
        }
    }

    /// The adapter over `directory`, for a test that gives the Firebase CLI a temporary
    /// directory of its own (the emulator harness does). Only in test builds (ARC-091).
    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub const fn in_directory(directory: PathBuf) -> Self {
        Self { directory }
    }
}

impl HubLocators for NativeHubLocators {
    fn read(&self) -> BoxFuture<'_, Result<Vec<LocatorFile>, Error>> {
        let directory = self.directory.clone();
        Box::pin(on_own_thread(move || read_locators(&directory)))
    }
}

/// The temporary directory as the Firebase CLI names it (KC-406), from the variables `variable`
/// gives, or `None` when that rule gives no absolute path. A variable that is empty counts as
/// not set, as it does for the CLI.
fn cli_temporary_directory(
    windows: bool,
    variable: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    let set = |name: &str| variable(name).filter(|value| !value.is_empty());
    let first = |names: &[&str]| names.iter().find_map(|name| set(name));
    let directory = if windows {
        match first(&["TEMP", "TMP"]) {
            Some(directory) => directory,
            None => {
                let mut directory = first(&["SystemRoot", "windir"])?;
                directory.push("\\temp");
                directory
            }
        }
    } else {
        first(&["TMPDIR", "TMP", "TEMP"]).unwrap_or_else(|| OsString::from("/tmp"))
    };
    // A relative path would be read from the CLI's working directory, which is not known here.
    // The form is judged by the text, as the rule of either system reads it, so that the rule
    // gives the same answer whichever system runs it.
    let text = directory.to_str()?;
    let absolute = if windows {
        text.starts_with(r"\\")
            || matches!(text.as_bytes(), [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
    } else {
        text.starts_with('/')
    };
    absolute.then(|| PathBuf::from(&directory))
}

/// The error of a temporary directory that cannot be listed. It names no path.
fn unreadable() -> Error {
    Error::new(
        Category::Internal,
        error_code!("locators.directory_unreadable"),
    )
}

/// The locator files of `directory` that belong to this process's account, the most recently
/// changed first.
fn read_locators(directory: &Path) -> Result<Vec<LocatorFile>, Error> {
    let owner = Owner::of_this_process(directory)?;
    read_locators_of(directory, &|metadata| owner.owns(metadata))
}

/// The locator files of `directory` for which `owned` holds, the most recently changed first. A
/// file that `owned` refuses is skipped before it is counted toward the limit of files.
fn read_locators_of(
    directory: &Path,
    owned: &dyn Fn(&Metadata) -> bool,
) -> Result<Vec<LocatorFile>, Error> {
    let listing = fs::read_dir(directory).map_err(|_| unreadable())?;
    let mut candidates: Vec<(SystemTime, String, Metadata)> = Vec::new();
    for entry in listing {
        let Ok(entry) = entry else { continue };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if locator_project(&name).is_none() {
            continue;
        }
        // `symlink_metadata` looks at the entry itself: a link is a link here, never its target.
        let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !metadata.file_type().is_file() || metadata.len() > limit_u64() || !owned(&metadata) {
            continue;
        }
        let changed = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        candidates.push((changed, name, metadata));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut files = Vec::new();
    for (_, name, looked_at) in candidates {
        if files.len() >= MAX_LOCATOR_FILES {
            break;
        }
        let Some(project) = locator_project(&name) else {
            continue;
        };
        if let Some(bytes) = read_regular(&directory.join(&name), &looked_at, owned) {
            files.push(LocatorFile::new(project.to_owned(), bytes));
        }
    }
    Ok(files)
}

fn limit_u64() -> u64 {
    u64::try_from(MAX_LOCATOR_BYTES).unwrap_or(u64::MAX)
}

/// The bytes of the regular file at `path`, when it is still the file `looked_at` described, is
/// still `owned`, and holds at most the limit; `None` otherwise.
fn read_regular(
    path: &Path,
    looked_at: &Metadata,
    owned: &dyn Fn(&Metadata) -> bool,
) -> Option<Vec<u8>> {
    let file = open_no_follow(path).ok()?;
    // What was opened is judged by its own handle: whatever the path names by now is not read
    // unless it is a regular file, the one looked at, of this account.
    let opened = file.metadata().ok()?;
    if !opened.file_type().is_file() || !same_file(looked_at, &opened) || !owned(&opened) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit_u64().saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= MAX_LOCATOR_BYTES).then_some(bytes)
}

/// Opens `path` for reading. On Windows a link is opened as itself
/// (`FILE_FLAG_OPEN_REPARSE_POINT`), so that its handle says it is a link and it is skipped.
#[cfg(windows)]
fn open_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_FLAG_OPEN_REPARSE_POINT` of the Windows API.
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)
}

/// Opens `path` for reading, never through a link (`O_NOFOLLOW`: a link put in the file's place
/// fails to open) and never waiting (`O_NONBLOCK`: a FIFO put there opens at once instead of
/// waiting for a writer, and is then refused as not a regular file). For a regular file the flag
/// changes nothing. [`same_file`] then refuses a file other than the one looked at.
#[cfg(unix)]
fn open_no_follow(path: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
}

/// Opens `path` for reading; [`same_file`] then refuses a file other than the one looked at.
#[cfg(not(any(unix, windows)))]
fn open_no_follow(path: &Path) -> std::io::Result<File> {
    File::open(path)
}

/// The account whose locator files are read.
enum Owner {
    /// The user ID this process's files get, on macOS and Linux.
    #[cfg(unix)]
    User(u32),
    /// Every file: on Windows the temporary directory is the user's own.
    #[cfg(not(unix))]
    Any,
}

impl Owner {
    /// The account this process runs as. On macOS and Linux it is read from a file the process
    /// creates in `directory` and removes at once: created with `O_CREAT | O_EXCL`, so that it
    /// is new and no other account's, and read through its own handle, so that nothing put at
    /// its name since counts. Its owner is the user ID the system gives this process's files,
    /// the one the Firebase CLI's files get when the same user runs it. The standard library
    /// offers no other way to learn that ID without `unsafe`.
    ///
    /// # Errors
    ///
    /// `locators.directory_unreadable` when no such file can be made: then no file is trusted.
    #[cfg(unix)]
    fn of_this_process(directory: &Path) -> Result<Self, Error> {
        use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
        let started = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.subsec_nanos());
        for attempt in 0_u32..8 {
            let path = directory.join(format!(
                ".firecraft-owner-{}-{started}-{attempt}",
                std::process::id()
            ));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)
            {
                Ok(file) => {
                    let owner = file.metadata().map(|metadata| metadata.uid());
                    drop(file);
                    // In a directory with the sticky bit, as shared temporary directories have,
                    // no other account can have renamed or replaced it.
                    let _ = fs::remove_file(&path);
                    return owner.map(Self::User).map_err(|_| unreadable());
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(unreadable()),
            }
        }
        Err(unreadable())
    }

    /// Every file is the user's on Windows.
    #[cfg(not(unix))]
    #[expect(
        clippy::unnecessary_wraps,
        reason = "the same signature as on macOS and Linux, where it can fail"
    )]
    fn of_this_process(_directory: &Path) -> Result<Self, Error> {
        Ok(Self::Any)
    }

    /// Whether the file `metadata` describes belongs to this account.
    #[cfg(unix)]
    fn owns(&self, metadata: &Metadata) -> bool {
        use std::os::unix::fs::MetadataExt as _;
        let Self::User(user) = self;
        metadata.uid() == *user
    }

    /// Whether the file `metadata` describes belongs to this account: always, on Windows.
    #[cfg(not(unix))]
    const fn owns(&self, _metadata: &Metadata) -> bool {
        true
    }
}

/// Whether `opened` is the file `looked_at` described: the same device and inode.
#[cfg(unix)]
fn same_file(looked_at: &Metadata, opened: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    looked_at.dev() == opened.dev() && looked_at.ino() == opened.ino()
}

/// On Windows the link itself was opened, so the handle's own type decides; nothing further to
/// compare.
#[cfg(not(unix))]
const fn same_file(_looked_at: &Metadata, _opened: &Metadata) -> bool {
    true
}

/// Where the thread puts its answer, and who waits for it.
struct Slot<T> {
    answer: Option<T>,
    waker: Option<Waker>,
}

/// Runs `job` on a thread of its own and completes with its answer.
async fn on_own_thread<T, F>(job: F) -> Result<T, Error>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, Error> + Send + 'static,
{
    let slot: Arc<Mutex<Slot<Result<T, Error>>>> = Arc::new(Mutex::new(Slot {
        answer: None,
        waker: None,
    }));
    let filled = Arc::clone(&slot);
    let started = std::thread::Builder::new()
        .name(String::from("firecraft-locators"))
        .spawn(move || {
            let answer = job();
            let mut slot = filled.lock().unwrap_or_else(PoisonError::into_inner);
            slot.answer = Some(answer);
            if let Some(waker) = slot.waker.take() {
                waker.wake();
            }
        });
    if started.is_err() {
        return Err(unreadable());
    }
    std::future::poll_fn(|context| {
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.answer.take() {
            Some(answer) => Poll::Ready(answer),
            None => {
                slot.waker = Some(context.waker().clone());
                Poll::Pending
            }
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "test code; a failed assumption fails the test"
    )]

    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use super::{NativeHubLocators, cli_temporary_directory, read_locators_of};
    use firecraft_ports::locators::{HubLocators, MAX_LOCATOR_BYTES, MAX_LOCATOR_FILES};
    use firecraft_testkit::{TempDir, covers};

    fn read(locators: &NativeHubLocators) -> Vec<(String, Vec<u8>)> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime
            .block_on(locators.read())
            .unwrap()
            .into_iter()
            .map(|file| (file.project().to_owned(), file.bytes().to_vec()))
            .collect()
    }

    fn touch(path: &std::path::Path, bytes: &[u8], age: u64) {
        fs::write(path, bytes).unwrap();
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(age))
            .unwrap();
    }

    #[test]
    fn only_regular_locator_files_within_the_limit_are_read() {
        covers!("CON-117", "ARC-004");
        let dir = TempDir::new("firecraft-locators").unwrap();
        let path = dir.path();
        touch(&path.join("hub-demo-old.json"), b"{\"pid\":1}", 100);
        touch(&path.join("hub-demo-new.json"), b"{\"pid\":2}", 10);
        touch(
            &path.join("hub-demo-limit.json"),
            &vec![b' '; MAX_LOCATOR_BYTES],
            50,
        );
        touch(
            &path.join("hub-demo-big.json"),
            &vec![b' '; MAX_LOCATOR_BYTES + 1],
            5,
        );
        touch(&path.join("other.json"), b"{}", 5);
        touch(&path.join("hub-.json"), b"{}", 5);
        fs::create_dir(path.join("hub-demo-folder.json")).unwrap();
        // A link named as a locator file, to a file that is one: never followed.
        let target = path.join("hub-demo-target.json");
        touch(&target, b"{\"pid\":3}", 200);
        let linked = make_link(&target, &path.join("hub-demo-link.json"));

        let found = read(&NativeHubLocators::in_directory(path.to_path_buf()));
        let projects: Vec<&str> = found.iter().map(|(project, _)| project.as_str()).collect();
        assert_eq!(
            projects,
            ["demo-new", "demo-limit", "demo-old", "demo-target"],
            "newest first; the big file, the folder, the link and other names left out"
        );
        assert_eq!(found[0].1, b"{\"pid\":2}");
        assert_eq!(found[1].1.len(), MAX_LOCATOR_BYTES);
        if !linked {
            eprintln!("this system refused to create a link: the link case was not exercised");
        }
    }

    #[test]
    fn at_most_the_limit_of_files_is_read_the_newest_first() {
        covers!("CON-117", "ARC-004");
        let dir = TempDir::new("firecraft-locators").unwrap();
        let count = MAX_LOCATOR_FILES + 6;
        for index in 0..count {
            let age = u64::try_from(index).unwrap() + 1;
            touch(
                &dir.path().join(format!("hub-demo-{index:03}.json")),
                b"{}",
                age,
            );
        }
        let found = read(&NativeHubLocators::in_directory(dir.path().to_path_buf()));
        assert_eq!(found.len(), MAX_LOCATOR_FILES);
        assert_eq!(found[0].0, "demo-000");
        assert_eq!(
            found[MAX_LOCATOR_FILES - 1].0,
            format!("demo-{:03}", MAX_LOCATOR_FILES - 1)
        );
    }

    /// Another account's files, which the owner check skips, are not counted toward the limit:
    /// as many of them as the limit, and newer, cannot push the user's own file out (T18). The
    /// owner here is told apart by size, since a test cannot make files of another account.
    #[test]
    fn files_of_another_account_are_skipped_before_they_are_counted() {
        covers!("CON-030", "SEC-061");
        let dir = TempDir::new("firecraft-locators").unwrap();
        touch(&dir.path().join("hub-demo-mine.json"), b"{\"pid\":1}", 500);
        for index in 0..MAX_LOCATOR_FILES + 6 {
            let age = u64::try_from(index).unwrap() + 1;
            touch(
                &dir.path().join(format!("hub-other-{index:03}.json")),
                b"not json, another account's",
                age,
            );
        }
        let other_size = u64::try_from(b"not json, another account's".len()).unwrap();
        let owned = move |metadata: &fs::Metadata| metadata.len() != other_size;
        let found = read_locators_of(dir.path(), &owned).unwrap();
        let projects: Vec<&str> = found.iter().map(|file| file.project()).collect();
        assert_eq!(projects, ["demo-mine"]);
    }

    #[test]
    fn a_directory_that_cannot_be_listed_is_an_error_that_names_no_path() {
        covers!("CON-117", "SEC-040");
        let dir = TempDir::new("firecraft-locators").unwrap();
        let missing = dir.path().join("missing-folder");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let error = runtime
            .block_on(NativeHubLocators::in_directory(missing).read())
            .unwrap_err();
        assert_eq!(error.code().as_str(), "locators.directory_unreadable");
        assert!(!format!("{error:?}").contains("missing-folder"));
    }

    /// An environment of the given variables.
    fn environment(
        variables: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<OsString> {
        move |name| {
            variables
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    /// Outside Windows the Firebase CLI takes the first of `TMPDIR`, `TMP` and `TEMP` that is
    /// set and not empty, else `/tmp` (KC-406); a relative directory is not followed.
    #[test]
    fn the_directory_is_the_one_the_cli_writes_to() {
        covers!("CON-117");
        let found = |variables| cli_temporary_directory(false, environment(variables));
        let all = &[("TEMP", "/c"), ("TMP", "/b"), ("TMPDIR", "/a")];
        assert_eq!(found(all), Some(PathBuf::from("/a")));
        assert_eq!(
            found(&[("TEMP", "/c"), ("TMP", "/b")]),
            Some(PathBuf::from("/b"))
        );
        assert_eq!(
            found(&[("TMPDIR", ""), ("TEMP", "/c")]),
            Some(PathBuf::from("/c"))
        );
        assert_eq!(found(&[]), Some(PathBuf::from("/tmp")));
        assert_eq!(found(&[("TEMPDIR", "/d")]), Some(PathBuf::from("/tmp")));
        assert_eq!(found(&[("TMPDIR", "relative/folder")]), None);
    }

    /// On Windows the CLI takes `TEMP` before `TMP`, where the standard library takes `TMP`
    /// first, and `temp` under the Windows directory when neither is set (KC-406). The rule
    /// reads text only, so the test runs on every system.
    #[test]
    fn on_windows_the_directory_is_the_one_the_cli_writes_to() {
        covers!("CON-117");
        let found = |variables| cli_temporary_directory(true, environment(variables));
        assert_eq!(
            found(&[("TMP", r"C:\b"), ("TEMP", r"C:\a")]),
            Some(PathBuf::from(r"C:\a"))
        );
        assert_eq!(
            found(&[("TMP", r"C:\b"), ("TEMP", "")]),
            Some(PathBuf::from(r"C:\b"))
        );
        assert_eq!(
            found(&[("windir", r"C:\w"), ("SystemRoot", r"C:\s")]),
            Some(PathBuf::from(r"C:\s\temp"))
        );
        assert_eq!(
            found(&[("windir", r"C:\w")]),
            Some(PathBuf::from(r"C:\w\temp"))
        );
        assert_eq!(found(&[]), None);
        assert_eq!(found(&[("TEMP", r"relative\folder")]), None);
        assert_eq!(
            found(&[("TEMP", r"\\server\share\temp")]),
            Some(PathBuf::from(r"\\server\share\temp"))
        );
        // This process: the rule's answer where it gives one.
        let expected = cli_temporary_directory(cfg!(windows), |name| std::env::var_os(name))
            .unwrap_or_else(std::env::temp_dir);
        assert_eq!(NativeHubLocators::system().directory, expected);
    }

    /// On macOS and Linux the files read are the process's own account's, learned from a file it
    /// makes and removes at once; that file is never left behind. On Windows the temporary
    /// directory is the user's own and every file counts.
    #[test]
    fn the_account_is_the_owner_of_a_file_the_process_makes() {
        covers!("CON-030");
        let dir = TempDir::new("firecraft-locators").unwrap();
        touch(&dir.path().join("hub-demo-mine.json"), b"{\"pid\":1}", 5);
        let owner = super::Owner::of_this_process(dir.path()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let mine = fs::metadata(dir.path().join("hub-demo-mine.json"))
                .unwrap()
                .uid();
            assert!(matches!(owner, super::Owner::User(user) if user == mine));
        }
        #[cfg(not(unix))]
        assert!(matches!(owner, super::Owner::Any));
        let found = read(&NativeHubLocators::in_directory(dir.path().to_path_buf()));
        assert_eq!(found.len(), 1);
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, [std::ffi::OsString::from("hub-demo-mine.json")]);
    }

    /// A FIFO put in a locator file's place after it was looked at opens at once and is refused:
    /// the reading thread never waits for a writer (SEC-061). Without `O_NONBLOCK` the open would
    /// wait for good, and this test would time out.
    #[test]
    fn a_fifo_in_a_files_place_is_refused_without_waiting() {
        covers!("CON-030", "SEC-061");
        // Windows has no FIFO that a path can name.
        #[cfg(unix)]
        a_fifo_is_refused_without_waiting();
    }

    #[cfg(unix)]
    fn a_fifo_is_refused_without_waiting() {
        let dir = TempDir::new("firecraft-locators").unwrap();
        let regular = dir.path().join("hub-demo-regular.json");
        touch(&regular, b"{\"pid\":1}", 5);
        let looked_at = fs::symlink_metadata(&regular).unwrap();
        let fifo = dir.path().join("hub-demo-fifo.json");
        #[expect(
            clippy::disallowed_methods,
            reason = "the test makes a FIFO with `mkfifo`, which no safe library call makes"
        )]
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let read = super::read_regular(&fifo, &looked_at, &|_: &fs::Metadata| true);
            let _ = sender.send(read);
        });
        let opened = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("the open returns at once");
        assert_eq!(opened, None);
        // A whole read of the directory, FIFO and all, ends within its limit.
        let found = read(&NativeHubLocators::in_directory(dir.path().to_path_buf()));
        assert_eq!(found.len(), 1);
    }

    /// Creates a link at `link` to `target`; false where the system refuses (Windows without the
    /// right to create links).
    fn make_link(target: &std::path::Path, link: &std::path::Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).unwrap();
            true
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link).is_ok()
        }
    }
}
