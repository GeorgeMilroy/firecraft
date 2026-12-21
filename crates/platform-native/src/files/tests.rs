//! Tests of the desktop files: each in a temporary folder of its own. No test opens a dialog;
//! the dialog lines are covered by the manual checks of the package.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "test code: sizes of a few kilobytes"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use firecraft_model::Category;
use firecraft_ports::{FileFilter, FileSink, FileSource};
use firecraft_testkit::kv::block_on;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::{TempDir, covers};

use super::{
    LINK_REFUSED, NOT_A_FILE, NOT_FOUND, NativeFilePicker, PathSink, PathSource, SINK_CLOSED,
};

fn temp(name: &str) -> TempDir {
    TempDir::new(&format!("firecraft-files-{name}")).unwrap()
}

/// Bytes that are not text and repeat with no short period, so a piece out of place shows.
fn sample(len: usize) -> Vec<u8> {
    (0..len)
        .map(|index| u8::try_from((index * 7 + index / 251) % 256).unwrap())
        .collect()
}

fn read_all(source: &mut PathSource, max: usize) -> Vec<Vec<u8>> {
    let mut pieces = Vec::new();
    while let Some(piece) = block_on(source.read(max)).unwrap() {
        pieces.push(piece);
    }
    pieces
}

/// What the folder holds, by name, sorted.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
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
fn a_source_reads_the_whole_file_in_pieces_of_at_most_max_and_then_ends() {
    covers!("SEC-061");
    let temp = temp("pieces");
    let path = temp.path().join("key.json");
    let bytes = sample(10_000);
    fs::write(&path, &bytes).unwrap();
    let mut source = PathSource::open(&path).unwrap();
    assert_eq!(source.size(), Some(10_000));
    let pieces = read_all(&mut source, 4_096);
    assert_eq!(
        pieces.iter().map(Vec::len).collect::<Vec<_>>(),
        [4_096, 4_096, 1_808]
    );
    assert_eq!(pieces.concat(), bytes);
    // The end stays the end.
    assert_eq!(block_on(source.read(4_096)).unwrap(), None);

    // An empty file ends at once.
    let empty = temp.path().join("empty.json");
    fs::write(&empty, b"").unwrap();
    let mut source = PathSource::open(&empty).unwrap();
    assert_eq!(source.size(), Some(0));
    assert_eq!(block_on(source.read(16)).unwrap(), None);
}

/// A piece is read into one buffer of the size it can have, never grown: a key file asked for
/// whole, up to the 64 KiB limit, comes back in a buffer exactly its size, so no allocation that
/// held part of it was freed on the way (CON-012). A file that grew after it was opened is still
/// read whole.
#[test]
fn a_piece_is_read_into_one_buffer_of_its_size_and_never_grown() {
    covers!("CON-012");
    let temp = temp("one-buffer");
    let path = temp.path().join("key.json");
    let bytes = sample(2_345);
    fs::write(&path, &bytes).unwrap();
    let mut source = PathSource::open(&path).unwrap();
    let piece = block_on(source.read(64 * 1024 + 1)).unwrap().unwrap();
    assert_eq!(piece, bytes);
    assert_eq!(piece.capacity(), bytes.len(), "allocated once, at its size");
    assert_eq!(block_on(source.read(64 * 1024 + 1)).unwrap(), None);

    // Pieces smaller than what is left are exactly the size asked for.
    let mut source = PathSource::open(&path).unwrap();
    let first = block_on(source.read(1_000)).unwrap().unwrap();
    assert_eq!((first.len(), first.capacity()), (1_000, 1_000));

    // Bytes appended after the file was opened are read after its first size.
    let mut source = PathSource::open(&path).unwrap();
    let mut longer = bytes.clone();
    longer.extend_from_slice(b"appended");
    fs::write(&path, &longer).unwrap();
    assert_eq!(read_all(&mut source, 64 * 1024 + 1).concat(), longer);
}

#[test]
fn reading_stops_when_the_caller_stops() {
    // A caller with a limit (a key file is refused above 64 KiB) reads one byte past it and
    // stops; nothing more of the file is read, and the source can still be dropped normally.
    covers!("SEC-061");
    let temp = temp("stop");
    let path = temp.path().join("big.json");
    fs::write(&path, sample(200_000)).unwrap();
    let mut source = PathSource::open(&path).unwrap();
    let limit = 64 * 1024;
    let mut read = 0;
    while read <= limit {
        let piece = block_on(source.read(limit + 1 - read)).unwrap().unwrap();
        assert!(piece.len() <= limit + 1 - read);
        read += piece.len();
    }
    assert_eq!(read, limit + 1);
    // The next piece starts exactly where the caller stopped: nothing was read ahead.
    let next = block_on(source.read(3)).unwrap().unwrap();
    assert_eq!(next, sample(200_000)[limit + 1..limit + 4]);
}

#[test]
fn the_name_is_the_file_name_without_its_folder() {
    covers!("SEC-006");
    let temp = temp("name");
    let folder = temp.path().join("nested folder");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("service account.json");
    fs::write(&path, b"{}").unwrap();
    let source = PathSource::open(&path).unwrap();
    assert_eq!(source.name(), "service account.json");
    // Nothing of the path is shown in its debug form either.
    let debug = format!("{source:?}");
    assert!(!debug.contains("service account"), "{debug}");
    assert!(!debug.contains("nested"), "{debug}");
}

#[test]
fn a_missing_or_unreadable_file_gives_a_stable_error_without_its_path() {
    covers!("SEC-040");
    let temp = temp("errors");
    let missing = temp.path().join("gone-secret-name.json");
    let error = PathSource::open(&missing).unwrap_err();
    assert_eq!(error.code(), NOT_FOUND);
    assert_eq!(error.category(), Category::NotFound);

    let folder = temp.path().join("a-folder-secret-name");
    fs::create_dir_all(&folder).unwrap();
    let error = PathSource::open(&folder).unwrap_err();
    assert_eq!(error.code(), NOT_A_FILE);

    // A file the user may not read, where the system lets a test take the right away.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = temp.path().join("locked-secret-name.json");
        fs::write(&locked, b"{}").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // A superuser reads it anyway; then there is no refusal to observe.
        if fs::read(&locked).is_err() {
            assert_eq!(
                PathSource::open(&locked).unwrap_err().code(),
                super::ACCESS_DENIED
            );
        }
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    }

    for error in [
        PathSource::open(&missing).unwrap_err(),
        PathSource::open(&folder).unwrap_err(),
    ] {
        let shown = format!("{error:?} {error}");
        assert!(!shown.contains("secret-name"), "{shown}");
        assert!(!shown.contains(&*temp.path().to_string_lossy()), "{shown}");
    }
}

#[test]
fn after_the_source_is_dropped_nothing_holds_the_file_and_it_was_never_changed() {
    // On Windows an open file that does not share deletion cannot be removed or replaced, so this
    // shows there that the source holds nothing once dropped; on every system it shows that the
    // file was neither changed nor removed by reading it (SEC-006).
    covers!("SEC-006");
    let temp = temp("dropped");
    let path = temp.path().join("key.json");
    let bytes = sample(3_000);
    fs::write(&path, &bytes).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let mut source = PathSource::open(&path).unwrap();
    assert_eq!(read_all(&mut source, 1_000).concat(), bytes);
    drop(source);
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"replaced").unwrap();
    fs::rename(&path, temp.path().join("moved.json")).unwrap();
    assert!(!path.exists());
}

#[test]
fn a_sinks_destination_appears_only_at_finish_and_whole() {
    covers!("LOC-005");
    let temp = temp("finish");
    let destination = temp.path().join("settings.json");
    let mut sink = PathSink::create(&destination).unwrap();
    let bytes = sample(50_000);
    for part in bytes.chunks(7_000) {
        block_on(sink.write(part.to_vec())).unwrap();
        assert!(
            !destination.exists(),
            "nothing at the destination before finish"
        );
    }
    // While it writes, the folder holds the temporary file and nothing else.
    let during = entries(temp.path());
    assert_eq!(during.len(), 1, "{during:?}");
    assert!(during[0].starts_with(".firecraft-") && during[0].ends_with(".part"));
    block_on(Box::new(sink).finish()).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    // Afterwards only the destination: the temporary file was renamed, not copied.
    assert_eq!(entries(temp.path()), ["settings.json"]);
}

#[test]
fn a_dropped_sink_leaves_nothing() {
    covers!("LOC-005");
    let temp = temp("drop");
    let destination = temp.path().join("settings.json");
    let mut sink = PathSink::create(&destination).unwrap();
    block_on(sink.write(b"partial".to_vec())).unwrap();
    drop(sink);
    assert!(entries(temp.path()).is_empty());

    // And a sink dropped before its first write.
    drop(PathSink::create(&destination).unwrap());
    assert!(entries(temp.path()).is_empty());
}

#[test]
fn an_existing_destination_is_replaced_only_at_finish() {
    covers!("LOC-005");
    let temp = temp("replace");
    let destination = temp.path().join("settings.json");
    fs::write(&destination, b"the old file").unwrap();

    // Dropped unfinished: the old file stays as it was.
    let mut sink = PathSink::create(&destination).unwrap();
    block_on(sink.write(b"new".to_vec())).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"the old file");
    drop(sink);
    assert_eq!(fs::read(&destination).unwrap(), b"the old file");

    // Finished: replaced whole, without a question (the save dialog asked it).
    let mut sink = PathSink::create(&destination).unwrap();
    block_on(sink.write(b"the new file".to_vec())).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"the old file");
    block_on(Box::new(sink).finish()).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"the new file");
    assert_eq!(entries(temp.path()), ["settings.json"]);
}

#[test]
fn a_link_or_a_file_at_the_temporary_name_is_refused_and_left_alone() {
    covers!("LOC-005");
    let temp = temp("link");
    let elsewhere = temp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let victim = elsewhere.join("victim.txt");
    fs::write(&victim, b"keep").unwrap();
    let folder = temp.path().join("chosen");
    fs::create_dir_all(&folder).unwrap();
    let destination = folder.join("settings.json");
    let name = ".firecraft-0000000000000000.part";
    let planted = folder.join(name);

    // A symbolic link, where this user may make one.
    if link_file(&victim, &planted) {
        let error = PathSink::create_named(&destination, name).unwrap_err();
        assert_eq!(error.code(), LINK_REFUSED);
        assert_eq!(fs::read(&victim).unwrap(), b"keep");
        fs::remove_file(&planted).unwrap();
    }
    // A plain file, which any user can plant: never adopted, never emptied.
    fs::write(&planted, b"someone else's").unwrap();
    let error = PathSink::create_named(&destination, name).unwrap_err();
    assert_eq!(error.code(), LINK_REFUSED);
    assert_eq!(fs::read(&planted).unwrap(), b"someone else's");
    assert!(!destination.exists());
    // The public constructor draws another name and succeeds beside it.
    drop(PathSink::create(&destination).unwrap());
    assert_eq!(entries(&folder), [name]);
}

#[test]
fn a_folder_that_cannot_hold_the_temporary_file_is_reported_before_anything_is_written() {
    covers!("LOC-005");
    let temp = temp("nofolder");
    // The folder does not exist (a removable drive taken out after the dialog closed).
    let destination = temp.path().join("absent").join("settings.json");
    let error = PathSink::create(&destination).unwrap_err();
    assert_eq!(error.code(), NOT_FOUND);
    // A destination that names no file.
    let error = PathSink::create(Path::new("")).unwrap_err();
    assert_eq!(error.code(), NOT_A_FILE);
    // A destination that is a folder: the sink is made, and `finish` refuses to replace it.
    let folder = temp.path().join("a-folder");
    fs::create_dir_all(&folder).unwrap();
    let sink = PathSink::create(&folder).unwrap();
    let error = block_on(Box::new(sink).finish()).unwrap_err();
    assert_ne!(error.code(), SINK_CLOSED);
    assert!(folder.is_dir());
    assert_eq!(entries(temp.path()), ["a-folder"]);
}

#[test]
fn the_picker_gives_the_dialog_only_filters_with_extensions_under_their_labels() {
    covers!("CON-010");
    let picker = NativeFilePicker::new(Arc::new(|key: &'static str| format!("<{key}>")));
    let filters = picker.dialog_filters(&[
        FileFilter {
            label_key: "files.json",
            extensions: vec!["json"],
        },
        FileFilter {
            label_key: "files.nothing",
            extensions: Vec::new(),
        },
    ]);
    assert_eq!(filters, [(String::from("<files.json>"), vec!["json"])]);
}

#[test]
fn a_dropped_file_is_opened_from_its_path_and_read_like_a_chosen_one() {
    covers!("CON-010", "SEC-006", "SEC-061");
    use firecraft_ports::FilePicker as _;
    let temp = temp("dropped");
    let path = temp.path().join("dropped-secret-name.json");
    let bytes = sample(5_000);
    fs::write(&path, &bytes).unwrap();
    let picker = NativeFilePicker::new(Arc::new(|key: &'static str| key.to_owned()));
    let mut source = block_on(picker.open_dropped(path.clone())).unwrap();
    assert_eq!(source.name(), "dropped-secret-name.json");
    assert_eq!(source.size(), Some(5_000));
    // Pieces of at most what was asked, and together the whole file.
    let mut read = Vec::new();
    while let Some(piece) = block_on(source.read(2_048)).unwrap() {
        assert!(piece.len() <= 2_048);
        read.extend(piece);
    }
    assert_eq!(read, bytes);
    drop(source);
    // Once dropped, nothing holds the file: it can be removed at once, and it was not changed.
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::remove_file(&path).unwrap();

    // The same refusals as a chosen file, without the path.
    let gone = block_on(picker.open_dropped(path)).err().unwrap();
    assert_eq!(gone.code(), NOT_FOUND);
    let folder = temp.path().join("a-dropped-folder");
    fs::create_dir_all(&folder).unwrap();
    let refused = block_on(picker.open_dropped(folder)).err().unwrap();
    assert_eq!(refused.code(), NOT_A_FILE);
    for error in [gone, refused] {
        let shown = format!("{error:?} {error}");
        assert!(!shown.contains("secret-name"), "{shown}");
        assert!(!shown.contains("a-dropped-folder"), "{shown}");
    }
}

proptest! {
    #![proptest_config(config(48))]

    /// Whatever sizes the caller asks for, one after another, the pieces are never longer than
    /// asked and put together are exactly the file.
    #[test]
    fn any_sequence_of_piece_sizes_reads_back_exactly_the_file(
        len in 0_usize..20_000,
        sizes in prop::collection::vec(1_usize..5_000, 1..40),
    ) {
        covers!(P: "SEC-061");
        let temp = temp("property");
        let path: PathBuf = temp.path().join("file.bin");
        let bytes = sample(len);
        fs::write(&path, &bytes).unwrap();
        let mut source = PathSource::open(&path).unwrap();
        let mut read = Vec::new();
        let mut turn = 0;
        loop {
            let max = sizes[turn % sizes.len()];
            turn += 1;
            match block_on(source.read(max)).unwrap() {
                Some(piece) => {
                    prop_assert!(!piece.is_empty() && piece.len() <= max);
                    read.extend_from_slice(&piece);
                }
                None => break,
            }
        }
        prop_assert_eq!(read, bytes);
    }
}
