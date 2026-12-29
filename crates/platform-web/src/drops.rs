//! Files dropped on the page (CON-010, UX-362).
//!
//! A browser hands over a dropped file as an object and never says where it lies, while the
//! interface opens a dropped file by its path, through [`firecraft_ports::FilePicker`]. So the
//! files of a drop are kept here under names of this module's own making, `dropped/<drop>/<name>`,
//! and the browser's file picker opens each once by that name ([`Held::take`]). Any other path
//! stays refused.
//!
//! What is kept is the browser's reference to a file, not its bytes: those are read piece by piece
//! when the file is opened, up to the limit of whoever reads (SEC-061), so a very large file costs
//! nothing before it is refused. A drop forgets the files of the one before that were not opened
//! (SEC-006), and at most [`MOST`] files of one drop are kept.
//!
//! The names and what is kept are plain data, tested on every target; the page's drag events are
//! in `web`.

use std::path::{Path, PathBuf};

use crate::files::FALLBACK_NAME;

/// The first part of every name given out.
const FOLDER: &str = "dropped";
/// The most files of one drop that are kept; the others are left out.
pub const MOST: usize = 16;
/// The longest name kept, in bytes: more than the names of the usual file systems need.
const MAX_NAME_BYTES: usize = 1024;

/// The files of the last drop that were not opened yet.
#[derive(Debug)]
pub struct Held<F> {
    drops: u64,
    files: Vec<(PathBuf, F)>,
}

impl<F> Default for Held<F> {
    fn default() -> Self {
        Self::new()
    }
}

impl<F> Held<F> {
    /// Nothing was dropped yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            drops: 0,
            files: Vec::new(),
        }
    }

    /// Keeps the files of a drop, each with its name, in place of those of the drop before.
    /// Returns the path each is opened by.
    pub fn keep(&mut self, files: impl IntoIterator<Item = (String, F)>) -> Vec<PathBuf> {
        self.drops = self.drops.wrapping_add(1);
        let drop = Path::new(FOLDER).join(self.drops.to_string());
        self.files = files
            .into_iter()
            .take(MOST)
            .enumerate()
            .map(|(index, (name, file))| {
                // A place of its own for each: two folders may each have given a `key.json`.
                (drop.join(index.to_string()).join(plain(&name)), file)
            })
            .collect();
        self.files.iter().map(|(path, _)| path.clone()).collect()
    }

    /// Lets go of every file kept: none of their paths opens anything any more.
    pub fn forget(&mut self) {
        self.files.clear();
    }

    /// The file kept as `path`, which is then kept no longer.
    pub fn take(&mut self, path: &Path) -> Option<F> {
        let index = self.files.iter().position(|(kept, _)| kept == path)?;
        Some(self.files.swap_remove(index).1)
    }
}

/// `name` as one part of a path: without separators, and never empty, `.` or `..`.
fn plain(name: &str) -> String {
    let mut kept = String::new();
    for c in name.chars() {
        if kept.len().saturating_add(c.len_utf8()) > MAX_NAME_BYTES {
            break;
        }
        kept.push(if matches!(c, '/' | '\\' | ':' | '\0') {
            '_'
        } else {
            c
        });
    }
    if matches!(kept.as_str(), "" | "." | "..") {
        FALLBACK_NAME.to_owned()
    } else {
        kept
    }
}

#[cfg(target_arch = "wasm32")]
pub mod web {
    //! The page's drag events, and the files its drops left.

    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use js_sys::Array;
    use wasm_bindgen::JsCast;
    use web_sys::{DataTransfer, DragEvent, Event, EventTarget, File};

    use super::Held;
    use crate::listening::Listener;

    thread_local! {
        /// The page has one thread, and one place for its drops.
        static HELD: RefCell<Held<File>> = const { RefCell::new(Held::new()) };
    }

    /// The file a drop left as `path`, once.
    pub(crate) fn take(path: &Path) -> Option<File> {
        HELD.with(|held| held.borrow_mut().take(path))
    }

    /// What files dragged over the page do. Places are in CSS pixels from the page's corner.
    #[derive(Clone, Debug, PartialEq)]
    pub enum Dragged {
        /// They are over the page; said again and again while they are.
        Over { x: f64, y: f64 },
        /// They left it, or the drag was given up.
        Left,
        /// They were dropped. Each path is opened once, by the browser's file picker.
        Dropped { x: f64, y: f64, paths: Vec<PathBuf> },
    }

    /// Tells a host of files dragged over the page, until it is dropped. A browser opens a file
    /// that a page does not take, in place of the page: a page that listens takes them all. Drags
    /// of anything but files are left to the browser.
    pub struct Drops {
        _listeners: Vec<Listener>,
    }

    impl Drops {
        /// Calls `dragged` for every drag of files, from now on.
        #[must_use]
        pub fn watch(dragged: impl FnMut(Dragged) + 'static) -> Self {
            let Some(window) = web_sys::window() else {
                return Self {
                    _listeners: Vec::new(),
                };
            };
            let target: &EventTarget = window.as_ref();
            let dragged = Rc::new(RefCell::new(dragged));
            let listeners = ["dragenter", "dragover", "dragleave", "drop"]
                .into_iter()
                .filter_map(|event| {
                    let dragged = Rc::clone(&dragged);
                    Listener::add(target, event, move |heard| {
                        // A call that comes while one runs is left out, not a failure.
                        if let Some(said) = said(event, &heard) {
                            match dragged.try_borrow_mut() {
                                Ok(mut dragged) => dragged(said),
                                // Nobody was told of its paths, so nobody opens them.
                                Err(_) if event == "drop" => forget(),
                                Err(_) => {}
                            }
                        }
                    })
                })
                .collect();
            Self {
                _listeners: listeners,
            }
        }

        /// Lets go of the files of the last drop that were not opened. The host calls it when it
        /// does not take a drop, or once it has opened what it wanted of one.
        pub fn forget(&self) {
            forget();
        }
    }

    impl Drop for Drops {
        fn drop(&mut self) {
            forget();
        }
    }

    /// Lets go of the files of the last drop, as [`Drops::forget`] does.
    pub fn forget() {
        HELD.with(|held| held.borrow_mut().forget());
    }

    /// What `heard` says of files, if it is about any, and keeps the browser from opening them.
    fn said(event: &str, heard: &Event) -> Option<Dragged> {
        let drag: &DragEvent = heard.dyn_ref()?;
        let transfer = drag.data_transfer()?;
        if !has_files(&transfer) {
            return None;
        }
        drag.prevent_default();
        let (x, y) = (f64::from(drag.client_x()), f64::from(drag.client_y()));
        Some(match event {
            "drop" => Dragged::Dropped {
                x,
                y,
                paths: keep(&transfer),
            },
            "dragleave" => Dragged::Left,
            _ => {
                transfer.set_drop_effect("copy");
                Dragged::Over { x, y }
            }
        })
    }

    fn has_files(transfer: &DataTransfer) -> bool {
        Array::from(&transfer.types())
            .iter()
            .any(|kind| kind.as_string().as_deref() == Some("Files"))
    }

    /// Keeps the files of a drop. The browser empties the list once the event is over.
    fn keep(transfer: &DataTransfer) -> Vec<PathBuf> {
        let Some(list) = transfer.files() else {
            return Vec::new();
        };
        let files = (0..list.length())
            .filter_map(|index| list.get(index))
            .map(|file| (file.name(), file));
        HELD.with(|held| held.borrow_mut().keep(files))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Held, MAX_NAME_BYTES, MOST};
    use firecraft_testkit::covers;

    fn named(names: &[&str]) -> Vec<(String, usize)> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| ((*name).to_owned(), index))
            .collect()
    }

    fn file_name(path: &Path) -> &str {
        path.file_name().unwrap().to_str().unwrap()
    }

    #[test]
    fn a_dropped_file_is_opened_once_by_the_path_it_was_given() {
        covers!("ARC-048");
        let mut held = Held::new();
        let paths = held.keep(named(&["key.json", "key.json"]));
        assert_eq!(paths.len(), 2);
        assert_ne!(paths[0], paths[1], "two files of one name are two files");
        assert_eq!(file_name(&paths[0]), "key.json");
        assert_eq!(held.take(&paths[1]), Some(1));
        assert_eq!(held.take(&paths[1]), None);
        assert_eq!(held.take(&paths[0]), Some(0));
        for other in ["key.json", "/etc/passwd", "dropped/1", ""] {
            assert_eq!(held.take(Path::new(other)), None, "{other}");
        }
    }

    #[test]
    fn a_drop_forgets_the_files_of_the_one_before() {
        covers!("ARC-048");
        let mut held = Held::new();
        let first = held.keep(named(&["key.json"]));
        let second = held.keep(named(&["key.json"]));
        assert_ne!(first, second);
        assert_eq!(held.take(&first[0]), None);
        assert_eq!(held.take(&second[0]), Some(0));
    }

    #[test]
    fn a_drop_that_is_forgotten_opens_nothing() {
        covers!("ARC-048");
        let mut held = Held::new();
        let paths = held.keep(named(&["key.json", "other.json"]));
        held.forget();
        assert!(paths.iter().all(|path| held.take(path).is_none()));
        assert_ne!(held.keep(named(&["key.json"]))[0], paths[0]);
    }

    #[test]
    fn a_drop_keeps_a_bounded_number_of_files_under_plain_names() {
        covers!("ARC-048");
        let mut held = Held::new();
        let many = (0..MOST * 3).map(|index| (format!("{index}.json"), index));
        assert_eq!(held.keep(many).len(), MOST);
        let long = "é".repeat(MAX_NAME_BYTES);
        let names = [
            "../../key.json",
            r"C:\key.json",
            "",
            ".",
            "..",
            "a\0b",
            &long,
        ];
        let paths = held.keep(named(&names));
        let shown: Vec<&str> = paths.iter().map(|path| file_name(path)).collect();
        assert_eq!(
            shown[..6],
            [
                ".._.._key.json",
                "C__key.json",
                "download",
                "download",
                "download",
                "a_b"
            ]
        );
        assert_eq!(shown[6].len(), MAX_NAME_BYTES);
        let folder = PathBuf::from("dropped").join("2");
        assert!(paths.iter().all(|path| path.starts_with(&folder)));
        assert!(paths.iter().all(|path| path.components().count() == 4));
    }
}
