//! The desktop `FilePicker`, `FileSource` and `FileSink`: the system's open and save dialogs,
//! and files read and written as streams (spec 002 section 5).
//!
//! # The dialogs
//!
//! [`NativeFilePicker`] shows the dialogs of `rfd` 0.18.0 (KC-080): on Windows the common item
//! dialog, on macOS the open and save panels, on Linux the file chooser of the desktop portal,
//! reached through `libdbus` loaded when a dialog is shown. These few lines are the only code of
//! the module that no test runs, because no test may open a dialog; the manual checks of the
//! package describe how they are checked on each system. Three things that version does are
//! relied on, read from its source:
//!
//! - **A cancel and a failure look the same.** Every dialog answers `None` both when the user
//!   cancels and when the dialog could not be shown (on Linux: no session bus, no portal, and no
//!   `zenity` program to fall back on). The picker can only report both as a cancel: an empty
//!   choice, never an error.
//! - **Where the dialog runs.** On Windows and Linux the dialog runs on a thread the crate starts,
//!   and the future waits for it; on macOS the panel is begun on the main thread as a sheet of
//!   the app's main window, and the future completes when the sheet closes. The future may be
//!   awaited on any runtime thread, but never by blocking the main thread: on macOS the sheet
//!   needs the main thread's event loop to show and to close.
//! - **No parent window is given.** On macOS the sheet attaches to the app's main window anyway.
//!   On Windows the dialog has no owner, so it is not modal to the app and can be hidden behind
//!   its window; on Linux the portal is not told which window asked. Giving a parent needs a
//!   window handle that is `Send`, which the window library does not hand out without `unsafe`.
//!
//! The save dialog asks whether to replace an existing file (the Windows save dialog by default,
//! KC entry proposed with the package; the macOS panel and the portal's chooser by their own
//! design). Its answer is final: [`PathSink`] replaces the file without asking again.
//!
//! # Reading
//!
//! [`PathSource`] opens the file once, when it is made, read-only, and keeps the open file and
//! the file's name, never the path (SEC-006). Each read returns at most the number of bytes the
//! caller asked for, so the caller's limits hold (SEC-061) and the memory used follows the
//! pieces, not the file's size (ARC-066). Dropping the source closes the file: nothing holds it
//! afterwards. Reads are plain blocking reads of the standard library, one piece per call: a
//! piece of a local file takes a few milliseconds, and the adapter needs no particular runtime.
//!
//! Each piece is read into one buffer allocated at the size the piece can have and never grown,
//! so the adapter leaves no copy of a key file in memory it freed; the caller erases the piece
//! (CON-012). Copies outside FireCraft's memory are out of its reach: the operating system keeps
//! the file's pages in its file cache, and the file itself stays on disk where the user put it.
//!
//! # Writing
//!
//! [`PathSink`] writes into a new file beside the destination, under a random name of its own
//! (`.firecraft-<random>.part`), created so that it cannot be an existing file or a link
//! ([`paths::open_private_file`] with [`Access::CreateNew`]). [`FileSink::finish`] flushes it to
//! disk and renames it over the destination, so the destination appears, or is replaced, only
//! whole; a sink dropped without finishing removes its file. When the destination's folder
//! cannot hold the temporary file (no right to write there, a read-only volume), the sink is not
//! made and the error says why: nothing was written anywhere. When the disk fills while writing,
//! the write fails and the temporary file is removed when the sink is dropped.
//!
//! No error carries a path, a file name or a message of the system (SEC-040).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::{BoxFuture, FileFilter, FilePicker, FileSink, FileSource};

use crate::paths::{self, Access};

/// The file could not be found, or was gone when it was opened.
pub const NOT_FOUND: ErrorCode = error_code!("files.not_found");
/// The system refused access to the file or its folder.
pub const ACCESS_DENIED: ErrorCode = error_code!("files.access_denied");
/// What was named is a folder or another thing that is not a plain file.
pub const NOT_A_FILE: ErrorCode = error_code!("files.not_a_file");
/// A link was found where the sink creates its temporary file.
pub const LINK_REFUSED: ErrorCode = error_code!("files.link_refused");
/// The disk or the user's quota is full.
pub const NO_SPACE: ErrorCode = error_code!("files.no_space");
/// Reading failed for another reason.
pub const READ_FAILED: ErrorCode = error_code!("files.read_failed");
/// Writing failed for another reason.
pub const WRITE_FAILED: ErrorCode = error_code!("files.write_failed");
/// A sink was used after it failed to finish.
pub const SINK_CLOSED: ErrorCode = error_code!("files.sink_closed");

/// How many random names the sink tries for its temporary file before it gives up.
const TEMPORARY_ATTEMPTS: u32 = 8;

/// The error of a failed read, by its kind; nothing of the system's message is kept.
fn read_error(error: &io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::NotFound => Error::new(Category::NotFound, NOT_FOUND),
        io::ErrorKind::PermissionDenied => Error::new(Category::Permission, ACCESS_DENIED),
        io::ErrorKind::IsADirectory => Error::new(Category::InvalidInput, NOT_A_FILE),
        _ => Error::new(Category::Internal, READ_FAILED),
    }
}

/// The error of a failed write, by its kind; nothing of the system's message is kept.
fn write_error(error: &io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::NotFound => Error::new(Category::NotFound, NOT_FOUND),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            Error::new(Category::Permission, ACCESS_DENIED)
        }
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            Error::new(Category::Quota, NO_SPACE)
        }
        io::ErrorKind::IsADirectory => Error::new(Category::InvalidInput, NOT_A_FILE),
        _ => Error::new(Category::Internal, WRITE_FAILED),
    }
}

/// The name of `path` without its folder, for display; empty when it has none.
fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A file the user chose, a dropped file or one the system handed to the app, read as a stream.
pub struct PathSource {
    file: File,
    name: String,
    size: u64,
    /// How many bytes were read so far.
    read: u64,
}

/// The size of a piece read past the size the file had when it was opened, for a file that grew
/// since: 64 KiB, the largest key file the interface accepts.
const AFTER_THE_END: usize = 64 * 1024;

impl PathSource {
    /// Opens the file at `path` for reading. This is also the constructor for a file dropped on
    /// the window: the path the system handed over is used once, here, and not kept.
    ///
    /// # Errors
    ///
    /// [`NOT_FOUND`], [`ACCESS_DENIED`], [`NOT_A_FILE`] for a folder, or [`READ_FAILED`].
    pub fn open(path: &Path) -> Result<Self, Error> {
        let file = File::open(path).map_err(|error| {
            // Windows refuses to open a folder as a file with "access denied"; say what it is.
            if fs::metadata(path).is_ok_and(|metadata| metadata.is_dir()) {
                Error::new(Category::InvalidInput, NOT_A_FILE)
            } else {
                read_error(&error)
            }
        })?;
        let metadata = file.metadata().map_err(|error| read_error(&error))?;
        if !metadata.is_file() {
            return Err(Error::new(Category::InvalidInput, NOT_A_FILE));
        }
        Ok(Self {
            file,
            name: display_name(path),
            size: metadata.len(),
            read: 0,
        })
    }

    /// The next piece of at most `max` bytes, or `None` at the end. A `max` of zero reads nothing
    /// and answers `None`, as the port's fake does.
    ///
    /// The piece is read into one buffer allocated before the first byte is read, at the size
    /// the piece can have: `max`, or less when the file, by the size it had when it was opened,
    /// has fewer bytes left. The buffer is filled in place and only ever shortened, never grown,
    /// so a key file's bytes are never left behind in an allocation that a growing buffer freed;
    /// the caller erases the one buffer it receives (CON-012). A file that grew after it was
    /// opened is still read whole, in further pieces of at most [`AFTER_THE_END`] bytes.
    fn piece(&mut self, max: usize) -> Result<Option<Vec<u8>>, Error> {
        if max == 0 {
            return Ok(None);
        }
        let left = usize::try_from(self.size.saturating_sub(self.read)).unwrap_or(usize::MAX);
        let size = if left == 0 {
            max.min(AFTER_THE_END)
        } else {
            max.min(left)
        };
        let mut piece = vec![0_u8; size];
        let mut filled = 0_usize;
        while let Some(room) = piece.get_mut(filled..).filter(|room| !room.is_empty()) {
            match self.file.read(room) {
                Ok(0) => break,
                Ok(count) => filled = filled.saturating_add(count),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    firecraft_model::secret::erase(&mut piece);
                    return Err(read_error(&error));
                }
            }
        }
        // Shortening keeps the allocation: the caller's erasing reaches all of it.
        piece.truncate(filled);
        self.read = self
            .read
            .saturating_add(u64::try_from(filled).unwrap_or(u64::MAX));
        if piece.is_empty() {
            return Ok(None);
        }
        Ok(Some(piece))
    }
}

impl std::fmt::Debug for PathSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The name is the user's: not in a `Debug` output (SEC-040).
        f.debug_struct("PathSource")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl FileSource for PathSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn size(&self) -> Option<u64> {
        Some(self.size)
    }

    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let result = self.piece(max);
        Box::pin(async move { result })
    }
}

/// A file the user chose to write: a temporary file beside it until [`FileSink::finish`].
pub struct PathSink {
    /// The open temporary file; `None` once it was closed by `finish`.
    file: Option<File>,
    temporary: PathBuf,
    destination: PathBuf,
}

impl PathSink {
    /// A sink that will write the file at `destination`, a path the user chose in a save dialog.
    /// The temporary file is created now, so that a folder that cannot hold it is reported before
    /// anything is written.
    ///
    /// # Errors
    ///
    /// [`NOT_A_FILE`] when `destination` names no file, [`ACCESS_DENIED`] or [`NO_SPACE`] when
    /// its folder cannot hold the temporary file, [`LINK_REFUSED`] when every name tried was
    /// taken by a link or a file, or [`WRITE_FAILED`].
    pub fn create(destination: &Path) -> Result<Self, Error> {
        let mut last = Error::new(Category::Internal, WRITE_FAILED);
        for _ in 0..TEMPORARY_ATTEMPTS {
            let name = temporary_name()?;
            match Self::create_named(destination, &name) {
                Ok(sink) => return Ok(sink),
                // A name that is taken, by a file or a link, is never used: try another.
                Err(error) if error.code() == LINK_REFUSED => last = error,
                Err(error) => return Err(error),
            }
        }
        Err(last)
    }

    /// The sink whose temporary file is `name` in the destination's folder.
    fn create_named(destination: &Path, name: &str) -> Result<Self, Error> {
        if destination.file_name().is_none() {
            return Err(Error::new(Category::InvalidInput, NOT_A_FILE));
        }
        let folder = match destination.parent() {
            Some(folder) if !folder.as_os_str().is_empty() => folder,
            _ => Path::new("."),
        };
        let temporary = folder.join(name);
        let (file, _) =
            paths::open_private_file(&temporary, Access::CreateNew).map_err(|error| {
                match error.kind() {
                    // Something is there already: a file, or a link to anywhere.
                    io::ErrorKind::AlreadyExists | io::ErrorKind::InvalidInput => {
                        Error::new(Category::Conflict, LINK_REFUSED)
                    }
                    _ => write_error(&error),
                }
            })?;
        Ok(Self {
            file: Some(file),
            temporary,
            destination: destination.to_path_buf(),
        })
    }

    fn append(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| Error::new(Category::Internal, SINK_CLOSED))?;
        file.write_all(bytes).map_err(|error| write_error(&error))
    }

    /// Flushes the temporary file to disk and renames it over the destination.
    fn complete(&mut self) -> Result<(), Error> {
        let file = self
            .file
            .take()
            .ok_or_else(|| Error::new(Category::Internal, SINK_CLOSED))?;
        file.sync_all().map_err(|error| write_error(&error))?;
        // Closed before the rename, which Windows refuses for some open files.
        drop(file);
        fs::rename(&self.temporary, &self.destination).map_err(|error| {
            if fs::metadata(&self.destination).is_ok_and(|metadata| metadata.is_dir()) {
                Error::new(Category::InvalidInput, NOT_A_FILE)
            } else {
                write_error(&error)
            }
        })?;
        if let Some(folder) = self.destination.parent()
            && !folder.as_os_str().is_empty()
        {
            // The rename is done; a folder that cannot be synced leaves it in the system's hands.
            let _ = paths::sync_dir(folder);
        }
        // Nothing is left to remove when the sink is dropped.
        self.temporary = PathBuf::new();
        Ok(())
    }
}

impl std::fmt::Debug for PathSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The paths are the user's: not in a `Debug` output (SEC-040).
        f.debug_struct("PathSink")
            .field("open", &self.file.is_some())
            .finish_non_exhaustive()
    }
}

impl Drop for PathSink {
    fn drop(&mut self) {
        // Unfinished, or `finish` failed: the temporary file goes, the destination is untouched.
        drop(self.file.take());
        if !self.temporary.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

impl FileSink for PathSink {
    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        let result = self.append(&bytes);
        Box::pin(async move { result })
    }

    fn finish(mut self: Box<Self>) -> BoxFuture<'static, Result<(), Error>> {
        let result = self.complete();
        drop(self);
        Box::pin(async move { result })
    }
}

/// A random name for a temporary file, hidden on Unix by its leading dot.
fn temporary_name() -> Result<String, Error> {
    let mut random = [0_u8; 8];
    getrandom::fill(&mut random)
        .map_err(|_| Error::new(Category::Internal, error_code!("random.unavailable")))?;
    let hex: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(".firecraft-{hex}.part"))
}

/// Puts the label key of a filter into the user's words; the interface supplies it, since this
/// crate holds no text (ARC-070).
pub type FilterLabels = Arc<dyn Fn(&'static str) -> String + Send + Sync>;

/// The system's open and save dialogs (see the module documentation).
#[derive(Clone)]
pub struct NativeFilePicker {
    labels: FilterLabels,
}

impl NativeFilePicker {
    /// A picker that shows each filter under the label `labels` gives for its key.
    #[must_use]
    pub fn new(labels: FilterLabels) -> Self {
        Self { labels }
    }

    /// The filters as the dialog takes them: a label and extensions without the dot. A filter
    /// with no extension is left out, because a dialog would show it as one that matches
    /// nothing.
    fn dialog_filters(&self, filters: &[FileFilter]) -> Vec<(String, Vec<&'static str>)> {
        filters
            .iter()
            .filter(|filter| !filter.extensions.is_empty())
            .map(|filter| ((self.labels)(filter.label_key), filter.extensions.clone()))
            .collect()
    }

    fn dialog(&self, filters: &[FileFilter]) -> rfd::AsyncFileDialog {
        self.dialog_filters(filters).into_iter().fold(
            rfd::AsyncFileDialog::new(),
            |dialog, (label, extensions)| dialog.add_filter(label, &extensions),
        )
    }
}

impl std::fmt::Debug for NativeFilePicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeFilePicker").finish_non_exhaustive()
    }
}

impl FilePicker for NativeFilePicker {
    fn pick_open(
        &self,
        filters: Vec<FileFilter>,
        multiple: bool,
    ) -> BoxFuture<'_, Result<Vec<Box<dyn FileSource>>, Error>> {
        let dialog = self.dialog(&filters);
        Box::pin(async move {
            // `None` is a cancel, or a dialog that could not be shown: see the module.
            let chosen = if multiple {
                dialog.pick_files().await.unwrap_or_default()
            } else {
                dialog.pick_file().await.into_iter().collect()
            };
            chosen
                .iter()
                .map(|handle| PathSource::open(handle.path()).map(|source| Box::new(source) as _))
                .collect()
        })
    }

    fn pick_save(
        &self,
        suggested_name: String,
        filters: Vec<FileFilter>,
    ) -> BoxFuture<'_, Result<Option<Box<dyn FileSink>>, Error>> {
        let dialog = self.dialog(&filters).set_file_name(suggested_name);
        Box::pin(async move {
            match dialog.save_file().await {
                Some(handle) => {
                    PathSink::create(handle.path()).map(|sink| Some(Box::new(sink) as _))
                }
                None => Ok(None),
            }
        })
    }

    /// The file the window system handed over for a drop, opened as [`PathSource::open`]
    /// opens a chosen one: once, read-only, a plain file only, keeping the open file and its
    /// name but not the path.
    fn open_dropped(&self, path: PathBuf) -> BoxFuture<'_, Result<Box<dyn FileSource>, Error>> {
        let opened = PathSource::open(&path).map(|source| Box::new(source) as Box<dyn FileSource>);
        drop(path);
        Box::pin(async move { opened })
    }
}

#[cfg(test)]
mod tests;
