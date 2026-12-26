//! Files and pickers in memory.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use firecraft_model::{Category, Error, error_code};

use super::{Faults, lock};
use crate::files::{FileFilter, FilePicker, FileSink, FileSource};
use crate::maybe_send::BoxFuture;

/// A [`FileSource`] over bytes in memory.
#[derive(Clone, Debug)]
pub struct FakeFileSource {
    name: String,
    bytes: VecDeque<u8>,
    size: u64,
    faults: Faults,
}

impl FakeFileSource {
    /// The operation name of `read`, for [`Faults::fail_next`].
    pub const READ: &'static str = "read";

    /// A file called `name` holding `bytes`.
    #[must_use]
    pub fn new(name: &str, bytes: Vec<u8>) -> Self {
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Self {
            name: name.to_owned(),
            bytes: bytes.into(),
            size,
            faults: Faults::default(),
        }
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }
}

impl FileSource for FakeFileSource {
    fn name(&self) -> &str {
        &self.name
    }

    fn size(&self) -> Option<u64> {
        Some(self.size)
    }

    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let result = match self.faults.take(Self::READ) {
            Some(error) => Err(error),
            None if self.bytes.is_empty() || max == 0 => Ok(None),
            None => {
                let take = max.min(self.bytes.len());
                Ok(Some(self.bytes.drain(..take).collect()))
            }
        };
        Box::pin(async move { result })
    }
}

/// What a [`FakeFileSink`] wrote: `None` until it finished successfully.
#[derive(Clone, Debug, Default)]
pub struct SinkContents(Arc<Mutex<Option<Vec<u8>>>>);

impl SinkContents {
    /// The finished file, or `None` if the sink was dropped or failed before finishing.
    #[must_use]
    pub fn get(&self) -> Option<Vec<u8>> {
        lock(&self.0).clone()
    }
}

/// A [`FileSink`] that collects bytes in memory and publishes them only on `finish`.
#[derive(Debug, Default)]
pub struct FakeFileSink {
    buffer: Vec<u8>,
    contents: SinkContents,
    faults: Faults,
}

impl FakeFileSink {
    /// The operation name of `write`, for [`Faults::fail_next`].
    pub const WRITE: &'static str = "write";
    /// The operation name of `finish`.
    pub const FINISH: &'static str = "finish";

    /// A sink, and the handle through which the test reads what it finished writing.
    #[must_use]
    pub fn new() -> (Self, SinkContents) {
        let sink = Self::default();
        let contents = sink.contents.clone();
        (sink, contents)
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }
}

impl FileSink for FakeFileSink {
    fn write(&mut self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        let result = match self.faults.take(Self::WRITE) {
            Some(error) => Err(error),
            None => {
                self.buffer.extend_from_slice(&bytes);
                Ok(())
            }
        };
        Box::pin(async move { result })
    }

    fn finish(self: Box<Self>) -> BoxFuture<'static, Result<(), Error>> {
        let result = match self.faults.take(Self::FINISH) {
            Some(error) => Err(error),
            None => {
                *lock(&self.contents.0) = Some(self.buffer);
                Ok(())
            }
        };
        Box::pin(async move { result })
    }
}

#[derive(Default)]
struct PickerState {
    opens: VecDeque<Vec<FakeFileSource>>,
    saves: VecDeque<Option<FakeFileSink>>,
    open_requests: Vec<(Vec<FileFilter>, bool)>,
    save_requests: Vec<String>,
    /// Files that a drop on the window may name, by path: each is served once.
    dropped: BTreeMap<PathBuf, FakeFileSource>,
    dropped_requests: Vec<PathBuf>,
    /// The dialogs stay open: whoever waits for an answer is woken once they are closed.
    held: bool,
    waiting: Vec<Waker>,
}

/// A [`FilePicker`] that answers with the choices the test queued. With nothing queued, it acts
/// as if the user cancelled.
#[derive(Clone, Default)]
pub struct FakeFilePicker {
    state: Arc<Mutex<PickerState>>,
    faults: Faults,
}

impl FakeFilePicker {
    /// The operation name of `pick_open`, for [`Faults::fail_next`].
    pub const PICK_OPEN: &'static str = "pick_open";
    /// The operation name of `pick_save`.
    pub const PICK_SAVE: &'static str = "pick_save";
    /// The operation name of `open_dropped`.
    pub const OPEN_DROPPED: &'static str = "open_dropped";

    /// A picker with nothing queued.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The fault queue.
    #[must_use]
    pub const fn faults(&self) -> &Faults {
        &self.faults
    }

    /// Every dialog stays open from now on, as while the user looks for a file.
    pub fn hold(&self) {
        lock(&self.state).held = true;
    }

    /// The user answers the dialogs that are open.
    pub fn release(&self) {
        let waiting = {
            let mut state = lock(&self.state);
            state.held = false;
            std::mem::take(&mut state.waiting)
        };
        waiting.into_iter().for_each(Waker::wake);
    }

    /// Waits while the dialogs stay open.
    fn closed(&self) -> impl Future<Output = ()> + Send + use<> {
        let state = self.state.clone();
        std::future::poll_fn(move |context| {
            let mut state = lock(&state);
            if state.held {
                state.waiting.push(context.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(())
        })
    }

    /// The user's answer to the next open dialog.
    pub fn choose_files(&self, files: Vec<FakeFileSource>) {
        lock(&self.state).opens.push_back(files);
    }

    /// The user's answer to the next save dialog: a sink, or `None` to cancel.
    pub fn choose_save(&self, sink: Option<FakeFileSink>) {
        lock(&self.state).saves.push_back(sink);
    }

    /// The suggested names of every save dialog shown.
    #[must_use]
    pub fn save_requests(&self) -> Vec<String> {
        lock(&self.state).save_requests.clone()
    }

    /// The filters and `multiple` flag of every open dialog shown.
    #[must_use]
    pub fn open_requests(&self) -> Vec<(Vec<FileFilter>, bool)> {
        lock(&self.state).open_requests.clone()
    }

    /// A file at `path` that a drop on the window may hand over: the next
    /// [`FilePicker::open_dropped`] of that path serves it, once.
    pub fn place_dropped(&self, path: impl Into<PathBuf>, file: FakeFileSource) {
        lock(&self.state).dropped.insert(path.into(), file);
    }

    /// The path of every dropped file asked for, in order.
    #[must_use]
    pub fn dropped_requests(&self) -> Vec<PathBuf> {
        lock(&self.state).dropped_requests.clone()
    }
}

impl std::fmt::Debug for FakeFilePicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeFilePicker").finish_non_exhaustive()
    }
}

impl FilePicker for FakeFilePicker {
    fn pick_open(
        &self,
        filters: Vec<FileFilter>,
        multiple: bool,
    ) -> BoxFuture<'_, Result<Vec<Box<dyn FileSource>>, Error>> {
        let result = match self.faults.take(Self::PICK_OPEN) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                state.open_requests.push((filters, multiple));
                let files = state.opens.pop_front().unwrap_or_default();
                if !multiple && files.len() > 1 {
                    Err(Error::new(
                        Category::Internal,
                        error_code!("fake.picker.too_many_files"),
                    ))
                } else {
                    Ok(files
                        .into_iter()
                        .map(|file| Box::new(file) as Box<dyn FileSource>)
                        .collect())
                }
            }
        };
        let closed = self.closed();
        Box::pin(async move {
            closed.await;
            result
        })
    }

    fn pick_save(
        &self,
        suggested_name: String,
        _filters: Vec<FileFilter>,
    ) -> BoxFuture<'_, Result<Option<Box<dyn FileSink>>, Error>> {
        let result = match self.faults.take(Self::PICK_SAVE) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                state.save_requests.push(suggested_name);
                Ok(state
                    .saves
                    .pop_front()
                    .flatten()
                    .map(|sink| Box::new(sink) as Box<dyn FileSink>))
            }
        };
        let closed = self.closed();
        Box::pin(async move {
            closed.await;
            result
        })
    }

    /// Serves the file placed at `path`, once; a path where none was placed is not found, as
    /// a file removed between the drop and the read would be.
    fn open_dropped(&self, path: PathBuf) -> BoxFuture<'_, Result<Box<dyn FileSource>, Error>> {
        let result = match self.faults.take(Self::OPEN_DROPPED) {
            Some(error) => Err(error),
            None => {
                let mut state = lock(&self.state);
                let file = state.dropped.remove(&path);
                state.dropped_requests.push(path);
                file.map(|file| Box::new(file) as Box<dyn FileSource>)
                    .ok_or_else(|| {
                        Error::new(
                            Category::NotFound,
                            error_code!("fake.picker.no_dropped_file"),
                        )
                    })
            }
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeFilePicker, FakeFileSink, FakeFileSource};
    use crate::fakes::block_on;
    use crate::files::{FilePicker, FileSink, FileSource};
    use firecraft_testkit::covers;
    use std::task::{Context, Waker};

    #[test]
    fn sources_stream_in_bounded_chunks() {
        covers!("ARC-020");
        let mut file = FakeFileSource::new("data.json", b"abcdefg".to_vec());
        assert_eq!(file.name(), "data.json");
        assert_eq!(file.size(), Some(7));
        let mut chunks = Vec::new();
        while let Some(chunk) = block_on(file.read(3)).unwrap().unwrap() {
            chunks.push(chunk);
        }
        assert_eq!(chunks, [b"abc".to_vec(), b"def".to_vec(), b"g".to_vec()]);
    }

    #[test]
    fn a_dialog_that_stays_open_answers_once_it_is_closed() {
        covers!("ARC-020");
        let picker = FakeFilePicker::new();
        picker.choose_files(vec![FakeFileSource::new("data.json", Vec::new())]);
        picker.hold();
        let mut chosen = picker.pick_open(Vec::new(), false);
        let mut context = Context::from_waker(Waker::noop());
        assert!(chosen.as_mut().poll(&mut context).is_pending());
        picker.release();
        assert_eq!(block_on(chosen).unwrap().unwrap().len(), 1);
    }

    #[test]
    fn sinks_publish_only_when_finished() {
        covers!("ARC-020");
        let (mut sink, contents) = FakeFileSink::new();
        block_on(sink.write(b"ab".to_vec())).unwrap().unwrap();
        assert_eq!(contents.get(), None);
        block_on(Box::new(sink).finish()).unwrap().unwrap();
        assert_eq!(contents.get(), Some(b"ab".to_vec()));

        let (mut dropped, contents) = FakeFileSink::new();
        block_on(dropped.write(b"partial".to_vec()))
            .unwrap()
            .unwrap();
        drop(dropped);
        assert_eq!(contents.get(), None);
    }

    #[test]
    fn a_dropped_file_is_served_once_from_its_path_and_read_as_a_stream() {
        covers!("ARC-020", "CON-010", "SEC-006");
        let picker = FakeFilePicker::new();
        picker.place_dropped(
            "/drop/key.json",
            FakeFileSource::new("key.json", b"abcde".to_vec()),
        );
        let mut file = block_on(picker.open_dropped("/drop/key.json".into()))
            .unwrap()
            .unwrap();
        assert_eq!(file.name(), "key.json");
        assert_eq!(
            block_on(file.read(3)).unwrap().unwrap(),
            Some(b"abc".to_vec())
        );
        assert_eq!(
            block_on(file.read(3)).unwrap().unwrap(),
            Some(b"de".to_vec())
        );
        assert_eq!(block_on(file.read(3)).unwrap().unwrap(), None);
        // Served once: the same path again, or one where nothing was placed, is not found.
        for path in ["/drop/key.json", "/drop/other.json"] {
            let refused = block_on(picker.open_dropped(path.into()))
                .unwrap()
                .err()
                .unwrap();
            assert_eq!(refused.category(), firecraft_model::Category::NotFound);
        }
        assert_eq!(picker.dropped_requests().len(), 3);
        // A fault queued for the operation is returned as the port's error.
        picker.faults().fail_next(
            FakeFilePicker::OPEN_DROPPED,
            firecraft_model::Error::new(
                firecraft_model::Category::Permission,
                firecraft_model::error_code!("test.denied"),
            ),
        );
        let failed = block_on(picker.open_dropped("/drop/key.json".into()))
            .unwrap()
            .err()
            .unwrap();
        assert_eq!(failed.category(), firecraft_model::Category::Permission);
    }

    #[test]
    fn picker_plays_choices_and_cancels_when_empty() {
        covers!("ARC-020");
        let picker = FakeFilePicker::new();
        assert!(
            block_on(picker.pick_open(Vec::new(), false))
                .unwrap()
                .unwrap()
                .is_empty()
        );
        picker.choose_files(vec![FakeFileSource::new("a", Vec::new())]);
        let files = block_on(picker.pick_open(Vec::new(), false))
            .unwrap()
            .unwrap();
        assert_eq!(files.len(), 1);
        assert!(
            block_on(picker.pick_save("out.json".into(), Vec::new()))
                .unwrap()
                .unwrap()
                .is_none()
        );
        let (sink, _) = FakeFileSink::new();
        picker.choose_save(Some(sink));
        assert!(
            block_on(picker.pick_save("out.json".into(), Vec::new()))
                .unwrap()
                .unwrap()
                .is_some()
        );
        assert_eq!(picker.save_requests(), ["out.json", "out.json"]);
        assert_eq!(picker.open_requests().len(), 2);
    }
}
