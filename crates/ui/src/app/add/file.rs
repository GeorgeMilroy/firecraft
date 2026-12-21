//! A key file arriving: chosen in the picker, dropped on the window, or handed over as the bytes
//! of a drop in the browser (CON-010, UX-362), read as a stream up to one byte more than a key
//! file may hold (SEC-061), so that the engine refuses a larger one by its size without the
//! interface ever holding more.
//!
//! The bytes are a secret from the first piece on: each piece is copied into one buffer that
//! erases itself and was made large enough at once, and the piece is erased. The file is
//! closed before anything else happens with its contents (SEC-006).

use std::sync::{Arc, Mutex, PoisonError};

use firecraft_model::secret::erase;
use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{BoxFuture, FileFilter, FilePicker, FileSource};

use super::{KEY_FILE_LIMIT, KEY_FILES};
use crate::wire;

/// A value a task on the spawner hands to the interface: put once, taken once.
pub(crate) struct Mailbox<T>(Arc<Mutex<Option<T>>>);

impl<T> Clone for Mailbox<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Mailbox<T> {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }

    pub(crate) fn put(&self, value: T) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// A file read: its name, for the messages about it, and its bytes, as a secret.
pub(crate) struct Read {
    pub name: String,
    pub bytes: SecretBytes,
}

/// The filter the picker offers: service account key files, which are JSON.
pub(crate) fn key_filter() -> Vec<FileFilter> {
    vec![FileFilter {
        label_key: KEY_FILES.english(),
        extensions: vec![wire!("json")],
    }]
}

/// Asks for a key file and reads it; `None` when the user cancelled.
pub(crate) async fn pick(picker: Arc<dyn FilePicker>) -> Result<Option<Read>, Error> {
    let mut chosen = picker.pick_open(key_filter(), false).await?;
    let Some(source) = chosen.pop() else {
        return Ok(None);
    };
    read(source).await.map(Some)
}

/// Reads the file at `path`, which a suggestion named (CON-126), through the platform's file
/// port as a dropped file is read. Only the desktop has paths to open.
pub(crate) async fn at_path(
    picker: Option<Arc<dyn FilePicker>>,
    path: String,
) -> Result<Read, Error> {
    let Some(picker) = picker else {
        return Err(Error::new(
            firecraft_model::Category::Unsupported,
            firecraft_model::error_code!("ui.add.no_file_access"),
        ));
    };
    let source = picker.open_dropped(std::path::PathBuf::from(path)).await?;
    read(source).await
}

/// Reads the file the system handed over for a drop.
pub(crate) async fn dropped(
    picker: Option<Arc<dyn FilePicker>>,
    file: egui::DroppedFileHandle,
) -> Result<Read, Error> {
    let source = open_dropped(picker, file).await?;
    read(source).await
}

/// On desktop a drop hands over a path, which the platform's picker opens as it opens a chosen
/// file.
#[cfg(not(target_arch = "wasm32"))]
async fn open_dropped(
    picker: Option<Arc<dyn FilePicker>>,
    file: egui::DroppedFileHandle,
) -> Result<Box<dyn FileSource>, Error> {
    let Some(picker) = picker else {
        return Err(Error::new(
            firecraft_model::Category::Unsupported,
            firecraft_model::error_code!("ui.add.no_file_access"),
        ));
    };
    let path = file.path().to_path_buf();
    drop(file);
    picker.open_dropped(path).await
}

/// In the browser a drop hands over the file itself, which eframe reads whole before the
/// interface sees a byte, so a very large file is in memory before any limit applies. The
/// bytes are wrapped so that they are read as any other file, up to the same limit.
#[cfg(target_arch = "wasm32")]
async fn open_dropped(
    _picker: Option<Arc<dyn FilePicker>>,
    file: egui::DroppedFileHandle,
) -> Result<Box<dyn FileSource>, Error> {
    let name = name_of(file.path());
    let bytes = file.bytes_async().await.map_err(|_| {
        Error::new(
            firecraft_model::Category::Internal,
            firecraft_model::error_code!("ui.add.drop_unreadable"),
        )
    })?;
    Ok(Box::new(Bytes::new(name, bytes)))
}

/// The name of a dropped file, without its folder.
#[cfg(target_arch = "wasm32")]
pub(crate) fn name_of(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Reads `source` a piece at a time, up to one byte more than a key file may hold.
pub(crate) async fn read(mut source: Box<dyn FileSource>) -> Result<Read, Error> {
    let limit = KEY_FILE_LIMIT.saturating_add(1);
    let mut bytes = SecretBytes::with_capacity(limit);
    while bytes.len() < limit {
        let wanted = limit.saturating_sub(bytes.len());
        match source.read(wanted).await? {
            Some(mut piece) if !piece.is_empty() => {
                // A source never gives more than asked; one that did would be cut here.
                let fits = piece.len().min(wanted);
                let _ = bytes.extend_within_capacity(piece.get(..fits).unwrap_or_default());
                erase(&mut piece);
            }
            _ => break,
        }
    }
    // Shown in messages about the file, cleaned and cut (SEC-128).
    let name = crate::app::view::file_name(source.name());
    // The file is no longer needed: it is closed before anything else happens (SEC-006).
    drop(source);
    Ok(Read { name, bytes })
}

/// Bytes a drop in the browser handed over, read as a file.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the browser's drops only")
)]
pub(crate) struct Bytes {
    name: String,
    bytes: Vec<u8>,
    offset: usize,
}

#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the browser's drops only")
)]
impl Bytes {
    pub(crate) fn new(name: String, bytes: Vec<u8>) -> Self {
        Self {
            name,
            bytes,
            offset: 0,
        }
    }
}

impl Drop for Bytes {
    fn drop(&mut self) {
        erase(&mut self.bytes);
    }
}

impl FileSource for Bytes {
    fn name(&self) -> &str {
        &self.name
    }

    fn size(&self) -> Option<u64> {
        u64::try_from(self.bytes.len()).ok()
    }

    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let end = self.offset.saturating_add(max).min(self.bytes.len());
        let piece = self
            .bytes
            .get(self.offset..end)
            .filter(|piece| !piece.is_empty())
            .map(<[u8]>::to_vec);
        self.offset = end;
        Box::pin(async move { Ok(piece) })
    }
}

/// Whether `bytes` are an OAuth client file as the Google Cloud console offers it: a JSON
/// object with a member `installed` or `web` whose value is an object (CON-129). Only the
/// names of the top-level members are looked at; nothing is kept and nothing is shown.
pub(crate) fn is_oauth_client(bytes: &[u8]) -> bool {
    let mut scan = Scan { bytes, at: 0 };
    scan.space();
    if !scan.eat(b'{') {
        return false;
    }
    loop {
        scan.space();
        let Some(name) = scan.string() else {
            return false;
        };
        scan.space();
        if !scan.eat(b':') {
            return false;
        }
        scan.space();
        let is_object = scan.peek() == Some(b'{');
        if is_object && (name == wire!("installed").as_bytes() || name == wire!("web").as_bytes()) {
            return true;
        }
        if !scan.value() {
            return false;
        }
        scan.space();
        if !scan.eat(b',') {
            return false;
        }
    }
}

/// A forward reader over JSON, enough to step over values without building them.
struct Scan<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Scan<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn step(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.step();
            true
        } else {
            false
        }
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.step();
        }
    }

    /// A string's raw bytes between its quotes, escapes left as they are.
    fn string(&mut self) -> Option<&'a [u8]> {
        if !self.eat(b'"') {
            return None;
        }
        let start = self.at;
        loop {
            match self.peek()? {
                b'"' => {
                    let text = self.bytes.get(start..self.at);
                    self.step();
                    return text;
                }
                b'\\' => {
                    self.step();
                    self.step();
                }
                _ => self.step(),
            }
        }
    }

    /// Steps over one value; `false` when the text ends first.
    fn value(&mut self) -> bool {
        let mut depth = 0_usize;
        loop {
            match self.peek() {
                None => return false,
                Some(b'"') => {
                    if self.string().is_none() {
                        return false;
                    }
                }
                Some(b'{' | b'[') => {
                    depth = depth.saturating_add(1);
                    self.step();
                }
                Some(b'}' | b']') => {
                    if depth == 0 {
                        return true;
                    }
                    depth = depth.saturating_sub(1);
                    self.step();
                }
                Some(b',') if depth == 0 => return true,
                Some(_) => self.step(),
            }
            if depth == 0 && matches!(self.peek(), Some(b',' | b'}')) {
                return true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_oauth_client;

    #[test]
    fn an_oauth_client_file_is_told_from_a_key_by_its_top_level_members() {
        firecraft_testkit::covers!("CON-129");
        assert!(is_oauth_client(
            br#"{"installed":{"client_id":"1.apps.example.com","redirect_uris":["http://localhost"]}}"#
        ));
        assert!(is_oauth_client(
            br#" { "note" : "a\"b", "list":[1,{"x":[2]}], "web" : {} } "#
        ));
        // A key, text, a member of another shape, and broken JSON are not.
        assert!(!is_oauth_client(
            br#"{"type":"service_account","project_id":"demo-project"}"#
        ));
        assert!(!is_oauth_client(br#"{"installed":"text"}"#));
        assert!(!is_oauth_client(b"hello"));
        assert!(!is_oauth_client(br#"{"other":{"installed":{}}}"#));
        assert!(!is_oauth_client(br#"{"a":"#));
    }
}
