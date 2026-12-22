//! A key file dropped on the window (CON-010, UX-362). Reading it is
//! [`firecraft_ui_core::app::add::file`]'s, as for a file chosen in the picker.

use std::sync::Arc;

use firecraft_model::Error;
use firecraft_model::secret::erase;
use firecraft_ports::{BoxFuture, FilePicker, FileSource};

pub(crate) use firecraft_ui_core::app::add::file::*;

/// Reads the file the system handed over for a drop.
pub async fn dropped(
    picker: Option<Arc<dyn FilePicker>>,
    file: egui::DroppedFileHandle,
) -> Result<Read, Error> {
    let source = open_dropped(picker, file).await?;
    read(source).await
}

/// On desktop a drop hands over a path, which the platform's picker opens as it opens a chosen
/// file.
#[cfg(not(target_arch = "wasm32"))]
pub async fn open_dropped(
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
pub async fn open_dropped(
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
pub fn name_of(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Bytes a drop in the browser handed over, read as a file.
#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the browser's drops only")
)]
pub struct Bytes {
    name: String,
    bytes: Vec<u8>,
    offset: usize,
}

#[cfg_attr(
    not(target_arch = "wasm32"),
    allow(dead_code, reason = "the browser's drops only")
)]
impl Bytes {
    pub fn new(name: String, bytes: Vec<u8>) -> Self {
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
