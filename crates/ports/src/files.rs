//! The `FileSource`, `FileSink` and `FilePicker` ports: files the user chose, read and written as
//! streams so that their size never decides the memory used (ARC-066).

use std::path::PathBuf;

use firecraft_model::Error;

use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// A file the user chose to read.
///
/// An adapter **must** read only this file, as a stream, and **must not** keep a reference that
/// lets it be read again after the source is dropped (SEC-006).
pub trait FileSource: MaybeSend {
    /// The file's name without its directory, for display.
    fn name(&self) -> &str;

    /// The size in bytes, if the platform knows it in advance.
    fn size(&self) -> Option<u64>;

    /// Up to `max` bytes, or `None` at the end of the file.
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>>;
}

/// A file the user chose to write.
///
/// An adapter **must** make the result appear only when [`FileSink::finish`] succeeds: a sink
/// dropped without finishing leaves no partial file behind (on desktop, a temporary file renamed
/// at the end).
pub trait FileSink: MaybeSend {
    /// Appends `bytes`.
    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>>;

    /// Completes the file.
    fn finish(self: Box<Self>) -> BoxFuture<'static, Result<(), Error>>;
}

/// A filter offered in a picker, such as "JSON files" with `json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    /// The translation key of the filter's label (ARC-070).
    pub label_key: &'static str,
    /// File extensions without the dot.
    pub extensions: Vec<&'static str>,
}

/// Asks the user to choose files to read or a place to write (spec 002 section 5).
///
/// When the user cancels, the result is empty, not an error. Directory pickers (the Storage folder
/// download of the capability matrix) are added with the Storage work of M5.
pub trait FilePicker: MaybeSend + MaybeSync {
    /// Lets the user choose one file, or several if `multiple`.
    fn pick_open(
        &self,
        filters: Vec<FileFilter>,
        multiple: bool,
    ) -> BoxFuture<'_, Result<Vec<Box<dyn FileSource>>, Error>>;

    /// Lets the user choose where to save, suggesting `suggested_name`.
    fn pick_save(
        &self,
        suggested_name: String,
        filters: Vec<FileFilter>,
    ) -> BoxFuture<'_, Result<Option<Box<dyn FileSink>>, Error>>;

    /// Opens, to read, the file at `path` that the system handed over when the user dropped it
    /// on the window (CON-010, UX-362). It is held to the rules of a file chosen in the picker:
    /// only this file is read, as a stream, and nothing that lets it be read again is kept once
    /// the source is dropped, not even the path (SEC-006). A platform whose drops carry the
    /// file's bytes rather than a path (the browser) refuses it; the interface reads those
    /// bytes itself.
    fn open_dropped(&self, path: PathBuf) -> BoxFuture<'_, Result<Box<dyn FileSource>, Error>>;
}
