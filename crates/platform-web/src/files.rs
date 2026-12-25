//! The browser's `FilePicker`, `FileSource` and `FileSink` (spec 002 section 5).
//!
//! The rules that need no browser, the `accept` value made from the filters and the name a
//! download is offered under, are plain data here and tested on every target. The adapters
//! themselves, in [`web`], exist only in the WebAssembly build.
//!
//! # Choosing files to read
//!
//! [`web::WebFilePicker`] makes an `<input type="file">` that is never put into the page, gives it
//! the `accept` value of [`accept_attribute`], and shows its picker. The HTML Standard shows a
//! file input's picker only while the page has *transient activation*, the short time after a
//! click or a key press that the browser measures itself (a few seconds at most), and consumes
//! it; without it a `click()` does nothing at all, and no event follows. Since egui handles the
//! user's click in a later frame, and the engine runs the command in a later task still, the
//! adapter checks first: where the browser offers `navigator.userActivation`, an inactive page
//! gives [`ACTIVATION_NEEDED`] at once, and `showPicker()`, where it exists, throws
//! `NotAllowedError` without activation, which gives the same error. The interface turns it into
//! "press the button again". A choice ends with a `change` event; a cancel with a `cancel` event,
//! which gives an empty choice.
//!
//! # Reading
//!
//! [`web::BlobSource`] reads a `File` (or a `Blob` made from bytes, for a paste) with
//! `Blob.slice` and `arrayBuffer()`, one piece of at most the size asked for at a time, so a large
//! file is never in memory whole (ARC-066). Dropping the source drops the only reference to the
//! file (SEC-006). Each piece is copied out of the `ArrayBuffer` the browser answered with, and
//! that `ArrayBuffer` is then overwritten with zeros; pasted bytes handed to a `Blob` are
//! overwritten likewise once the `Blob` holds them (CON-012). The browser's own copies, the
//! `File` or `Blob` and whatever it read them through, are out of FireCraft's reach.
//!
//! # Writing
//!
//! A browser cannot ask where to save without the File System Access API, which not every
//! browser has; M1 does not use it. [`web::DownloadSink`] hands each part to the browser as a
//! `Blob` as it comes, so the parts are held by the browser and not in WebAssembly memory, and
//! at [`FileSink::finish`] joins them into one `Blob` and starts a download through a link with
//! the name [`download_name`] makes, as the capability matrix says ("File picker and download").
//! The link's object URL is revoked a while after the click. A sink dropped unfinished starts no
//! download and leaves nothing.
//!
//! No content security policy directive governs `Blob`, object URLs or a link that is never put
//! into the page; nothing here adds markup, style or script to the page (SEC-070).

use firecraft_model::{ErrorCode, error_code};
use firecraft_ports::FileFilter;

/// The page has no transient activation left for a picker: the user must press the button
/// again.
pub const ACTIVATION_NEEDED: ErrorCode = error_code!("files.activation_needed");
/// The browser could not show the picker for another reason.
pub const PICKER_FAILED: ErrorCode = error_code!("files.picker_failed");
/// The browser could not read the file (it changed or disappeared after it was chosen).
pub const READ_FAILED: ErrorCode = error_code!("files.read_failed");
/// The browser could not start the download.
pub const DOWNLOAD_FAILED: ErrorCode = error_code!("files.download_failed");
/// A page opens no path of the user's: only the paths that a drop on the page was given
/// ([`crate::drops`]), each once.
pub const DROP_HAS_NO_PATH: ErrorCode = error_code!("files.drop_has_no_path");

/// The name a download gets when nothing of the suggested name is left.
pub const FALLBACK_NAME: &str = "download";

/// The longest download name, in bytes: below the 255 bytes most file systems allow, leaving
/// room for a browser's own " (1)".
pub const MAX_NAME_BYTES: usize = 200;

/// The `accept` value of a file input for `filters`: each extension with a dot, once, separated
/// by commas. An extension that holds anything but ASCII letters, digits, `-`, `_` and `+` is
/// left out, so that no filter can widen or break the list; an empty result means no `accept`.
#[must_use]
pub fn accept_attribute(filters: &[FileFilter]) -> String {
    let mut seen: Vec<String> = Vec::new();
    for extension in filters.iter().flat_map(|filter| filter.extensions.iter()) {
        let bare = extension.strip_prefix('.').unwrap_or(extension);
        let plain = !bare.is_empty()
            && bare
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'));
        let dotted = format!(".{}", bare.to_ascii_lowercase());
        if plain && !seen.contains(&dotted) {
            seen.push(dotted);
        }
    }
    seen.join(",")
}

/// Whether `c` cannot be part of a download name: a path separator, a character Windows refuses
/// in a name, a control character, or a direction override that could disguise an extension.
fn refused_in_name(c: char) -> bool {
    matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        || c.is_control()
        || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The name a download is offered under: `suggested` without anything that could name a folder
/// or disguise the name, without leading and trailing spaces and dots, at most
/// [`MAX_NAME_BYTES`] bytes, and [`FALLBACK_NAME`] when nothing is left. The browser applies its
/// own rules on top.
#[must_use]
pub fn download_name(suggested: &str) -> String {
    let kept: String = suggested.chars().filter(|c| !refused_in_name(*c)).collect();
    let trimmed = kept.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let mut name = String::new();
    for c in trimmed.chars() {
        if name.len().saturating_add(c.len_utf8()) > MAX_NAME_BYTES {
            break;
        }
        name.push(c);
    }
    let name = name.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if name.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        name.to_owned()
    }
}

/// The adapters, in the WebAssembly build only.
#[cfg(target_arch = "wasm32")]
pub mod web {
    use firecraft_model::{Category, Error, ErrorCode, error_code};
    use firecraft_ports::{BoxFuture, FileFilter, FilePicker, FileSink, FileSource};
    use js_sys::futures::JsFuture;
    use js_sys::{Array, Promise, Reflect, Uint8Array};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use web_sys::{Blob, BlobPropertyBag, File, HtmlAnchorElement, HtmlInputElement, Url};

    use super::{
        ACTIVATION_NEEDED, DOWNLOAD_FAILED, DROP_HAS_NO_PATH, PICKER_FAILED, READ_FAILED,
        accept_attribute, download_name,
    };

    /// How long after the download's click its object URL is revoked, in milliseconds. The
    /// browser resolves the URL when the click navigates, but some browsers have fetched a
    /// revoked URL's download late; a minute leaves room for a slow start, and the `Blob` is
    /// released then.
    const REVOKE_AFTER_MS: i32 = 60_000;

    fn error(category: Category, code: ErrorCode) -> Error {
        Error::new(category, code)
    }

    fn internal(code: ErrorCode) -> Error {
        error(Category::Internal, code)
    }

    fn document() -> Result<web_sys::Document, Error> {
        web_sys::window()
            .ok_or_else(|| internal(error_code!("browser.no_window")))?
            .document()
            .ok_or_else(|| internal(error_code!("page.no_document")))
    }

    fn activation_needed() -> Error {
        error(Category::Permission, ACTIVATION_NEEDED)
    }

    /// Whether the page has transient activation, where the browser can say.
    fn has_activation() -> Option<bool> {
        let navigator = web_sys::window()?.navigator();
        let offered = Reflect::has(&navigator, &JsValue::from_str("userActivation")).ok()?;
        offered.then(|| navigator.user_activation().is_active())
    }

    /// The browser's file picker over an `<input type="file">` (see the module documentation).
    #[derive(Clone, Copy, Debug, Default)]
    pub struct WebFilePicker;

    impl WebFilePicker {
        async fn open(
            filters: Vec<FileFilter>,
            multiple: bool,
        ) -> Result<Vec<Box<dyn FileSource>>, Error> {
            if has_activation() == Some(false) {
                return Err(activation_needed());
            }
            let input: HtmlInputElement = document()?
                .create_element("input")
                .map_err(|_| internal(PICKER_FAILED))?
                .dyn_into()
                .map_err(|_| internal(PICKER_FAILED))?;
            input.set_type("file");
            input.set_multiple(multiple);
            let accept = accept_attribute(&filters);
            if !accept.is_empty() {
                input.set_accept(&accept);
            }
            // The listeners exist before the picker shows, so no answer is missed. A choice and a
            // cancel both settle the promise; which one it was is read from the files.
            let mut listening = Ok(());
            let answered = Promise::new(&mut |resolve, _reject| {
                for event in ["change", "cancel"] {
                    if input
                        .add_event_listener_with_callback(event, &resolve)
                        .is_err()
                    {
                        listening = Err(internal(PICKER_FAILED));
                    }
                }
            });
            listening?;
            show(&input)?;
            JsFuture::from(answered)
                .await
                .map_err(|_| internal(PICKER_FAILED))?;
            let Some(list) = input.files() else {
                return Ok(Vec::new());
            };
            let chosen = (0..list.length())
                .filter_map(|index| list.get(index))
                .map(|file| Box::new(BlobSource::from_file(file)) as Box<dyn FileSource>)
                .collect();
            Ok(chosen)
        }
    }

    /// Shows the picker of `input`: `showPicker()` where it exists, `click()` otherwise.
    fn show(input: &HtmlInputElement) -> Result<(), Error> {
        let offered = Reflect::has(input, &JsValue::from_str("showPicker")).unwrap_or(false);
        if !offered {
            input.click();
            return Ok(());
        }
        input.show_picker().map_err(|thrown| {
            let name = thrown
                .dyn_ref::<web_sys::DomException>()
                .map(web_sys::DomException::name);
            if name.as_deref() == Some("NotAllowedError") {
                activation_needed()
            } else {
                internal(PICKER_FAILED)
            }
        })
    }

    impl FilePicker for WebFilePicker {
        fn pick_open(
            &self,
            filters: Vec<FileFilter>,
            multiple: bool,
        ) -> BoxFuture<'_, Result<Vec<Box<dyn FileSource>>, Error>> {
            Box::pin(Self::open(filters, multiple))
        }

        /// No dialog: the browser decides where a download goes. The sink downloads the file
        /// under the suggested name when it finishes.
        fn pick_save(
            &self,
            suggested_name: String,
            _filters: Vec<FileFilter>,
        ) -> BoxFuture<'_, Result<Option<Box<dyn FileSink>>, Error>> {
            let sink = DownloadSink::new(&suggested_name);
            Box::pin(async move { Ok(Some(Box::new(sink) as Box<dyn FileSink>)) })
        }

        /// The file a drop on the page left as `path` ([`crate::drops`]), once. Every other path
        /// is refused: a page opens none.
        fn open_dropped(
            &self,
            path: std::path::PathBuf,
        ) -> BoxFuture<'_, Result<Box<dyn FileSource>, Error>> {
            let file = crate::drops::web::take(&path);
            Box::pin(async move {
                file.map(|file| Box::new(BlobSource::from_file(file)) as Box<dyn FileSource>)
                    .ok_or_else(|| error(Category::Unsupported, DROP_HAS_NO_PATH))
            })
        }
    }

    /// A file the user chose, dropped or pasted, read piece by piece.
    #[derive(Debug)]
    pub struct BlobSource {
        blob: Blob,
        name: String,
        size: f64,
        offset: f64,
    }

    impl BlobSource {
        /// A source over a `File` the browser handed over: from a file input or a drop.
        #[must_use]
        pub fn from_file(file: File) -> Self {
            let name = file.name();
            let size = file.size();
            Self {
                blob: file.into(),
                name,
                size,
                offset: 0.0,
            }
        }

        /// A source over bytes, such as pasted text, shown under `name`. The bytes are handed to
        /// the browser and read back in pieces like a file's.
        ///
        /// # Errors
        ///
        /// [`READ_FAILED`] when the browser cannot make a `Blob`.
        pub fn from_bytes(name: &str, bytes: &[u8]) -> Result<Self, Error> {
            let array = Uint8Array::from(bytes);
            let parts = Array::of1(&array);
            let made = Blob::new_with_u8_array_sequence(&parts);
            // The `Blob` holds its own copy: the array copied out of WebAssembly memory is
            // overwritten, whether or not the `Blob` was made (CON-012).
            crate::subtle::clear(&array);
            let blob = made.map_err(|_| internal(READ_FAILED))?;
            let size = blob.size();
            Ok(Self {
                blob,
                name: name.to_owned(),
                size,
                offset: 0.0,
            })
        }

        async fn piece(&mut self, max: usize) -> Result<Option<Vec<u8>>, Error> {
            if max == 0 || self.offset >= self.size {
                return Ok(None);
            }
            // A piece is at most `max` bytes; `f64` counts exactly up to 2^53, far beyond a file.
            #[expect(
                clippy::cast_precision_loss,
                reason = "a piece size below 2^53 converts exactly"
            )]
            let end = (self.offset + max.min(1 << 52) as f64).min(self.size);
            let slice = self
                .blob
                .slice_with_f64_and_f64(self.offset, end)
                .map_err(|_| internal(READ_FAILED))?;
            let buffer = JsFuture::from(slice.array_buffer())
                .await
                .map_err(|_| internal(READ_FAILED))?;
            // Copied into a buffer made at its length, after which the browser's `ArrayBuffer`
            // is overwritten, so that the piece (a key file's, perhaps) is left in no buffer of
            // the page's (CON-012). The `File` itself, and any copy the browser keeps of it,
            // belong to the browser and cannot be erased from here.
            let piece = crate::subtle::take_bytes(&buffer);
            self.offset = end;
            Ok((!piece.is_empty()).then_some(piece))
        }
    }

    impl FileSource for BlobSource {
        fn name(&self) -> &str {
            &self.name
        }

        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a file's size is a whole number of bytes below 2^53"
        )]
        fn size(&self) -> Option<u64> {
            Some(self.size as u64)
        }

        fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
            Box::pin(self.piece(max))
        }
    }

    /// A file written as a download (see the module documentation).
    #[derive(Debug)]
    pub struct DownloadSink {
        name: String,
        parts: Array,
    }

    impl DownloadSink {
        /// A sink that downloads its file as [`download_name`] of `suggested_name`.
        #[must_use]
        pub fn new(suggested_name: &str) -> Self {
            Self {
                name: download_name(suggested_name),
                parts: Array::new(),
            }
        }

        /// The link that downloads what was written, and its object URL, which the caller
        /// revokes. [`FileSink::finish`] clicks it; a test reads it instead, so that nothing is
        /// downloaded.
        ///
        /// # Errors
        ///
        /// [`DOWNLOAD_FAILED`] when the browser cannot make the `Blob`, its URL or the link.
        pub fn into_link(self) -> Result<(HtmlAnchorElement, String), Error> {
            let options = BlobPropertyBag::new();
            options.set_type("application/octet-stream");
            let blob = Blob::new_with_blob_sequence_and_options(&self.parts, &options)
                .map_err(|_| internal(DOWNLOAD_FAILED))?;
            let url =
                Url::create_object_url_with_blob(&blob).map_err(|_| internal(DOWNLOAD_FAILED))?;
            let link: HtmlAnchorElement = match document()?
                .create_element("a")
                .ok()
                .and_then(|element| element.dyn_into().ok())
            {
                Some(link) => link,
                None => {
                    let _ = Url::revoke_object_url(&url);
                    return Err(internal(DOWNLOAD_FAILED));
                }
            };
            link.set_href(&url);
            link.set_download(&self.name);
            Ok((link, url))
        }
    }

    /// Revokes `url` after [`REVOKE_AFTER_MS`]; at once if no timer can be set.
    fn revoke_later(url: String) {
        let Some(window) = web_sys::window() else {
            let _ = Url::revoke_object_url(&url);
            return;
        };
        let pending = url.clone();
        let revoke = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&pending);
        });
        if window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                revoke.unchecked_ref(),
                REVOKE_AFTER_MS,
            )
            .is_err()
        {
            let _ = Url::revoke_object_url(&url);
        }
    }

    impl FileSink for DownloadSink {
        fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
            // Each part becomes a `Blob` at once: the browser holds it, WebAssembly memory does not.
            let result =
                Blob::new_with_u8_array_sequence(&Array::of1(&Uint8Array::from(bytes.as_slice())))
                    .map(|part| {
                        self.parts.push(&part);
                    })
                    .map_err(|_| internal(DOWNLOAD_FAILED));
            Box::pin(async move { result })
        }

        fn finish(self: Box<Self>) -> BoxFuture<'static, Result<(), Error>> {
            let result = (*self).into_link().map(|(link, url)| {
                link.click();
                revoke_later(url);
            });
            Box::pin(async move { result })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FALLBACK_NAME, MAX_NAME_BYTES, accept_attribute, download_name};
    use firecraft_ports::FileFilter;
    use firecraft_testkit::covers;

    fn filter(extensions: Vec<&'static str>) -> FileFilter {
        FileFilter {
            label_key: "files.any",
            extensions,
        }
    }

    #[test]
    fn the_accept_value_lists_each_plain_extension_once_with_its_dot() {
        covers!("CON-010");
        assert_eq!(accept_attribute(&[]), "");
        assert_eq!(accept_attribute(&[filter(vec!["json"])]), ".json");
        assert_eq!(
            accept_attribute(&[filter(vec!["json", ".JSON", "txt"]), filter(vec!["json"])]),
            ".json,.txt"
        );
        // Nothing that could add another entry or a MIME type gets through.
        assert_eq!(
            accept_attribute(&[filter(vec![
                "", ".", "js,on", "image/*", "a b", "x\"y", "tar.gz"
            ])]),
            ""
        );
        assert_eq!(
            accept_attribute(&[filter(vec!["c++", "my_ext", "x-y"])]),
            ".c++,.my_ext,.x-y"
        );
    }

    #[test]
    fn a_download_name_names_no_folder_and_hides_no_extension() {
        covers!("LOC-005");
        assert_eq!(
            download_name("firecraft-settings.json"),
            "firecraft-settings.json"
        );
        assert_eq!(download_name("../../etc/passwd"), "etcpasswd");
        assert_eq!(
            download_name(r"C:\Users\a\settings.json"),
            "CUsersasettings.json"
        );
        assert_eq!(download_name("  .hidden.json. "), "hidden.json");
        assert_eq!(download_name("a\u{0}b\nc\u{7f}.json"), "abc.json");
        // A right-to-left override would show "settings.json" for a name ending in ".exe".
        assert_eq!(
            download_name("settings\u{202e}nosj.exe"),
            "settingsnosj.exe"
        );
        for empty in ["", "   ", "...", "/\\:*?\"<>|", "\u{202e}"] {
            assert_eq!(download_name(empty), FALLBACK_NAME, "{empty:?}");
        }
        // Long names are cut on a character boundary, within the limit.
        let long = "é".repeat(300);
        let cut = download_name(&long);
        assert!(cut.len() <= MAX_NAME_BYTES && cut.len() >= MAX_NAME_BYTES - 1);
        assert!(cut.chars().all(|c| c == 'é'));
    }
}
