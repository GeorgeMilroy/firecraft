//! Writing the activity log to a file that the user chooses (JOB-122).

use firecraft_engine::Invoker;
use firecraft_engine::commands::activity::{Export, ExportParams};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_ports::{FileFilter, FilePicker};

use crate::wire;

/// The label of the picker's filter, which the host translates.
pub const LOG_FILES: firecraft_i18n::Key = firecraft_i18n::key!("Activity logs");

/// What was written, and what was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exported {
    pub asked: ExportParams,
    pub entries: usize,
    /// Entries that cannot be read, and are not in the file (LOC-015).
    pub unreadable: u64,
}

impl Exported {
    #[must_use]
    pub fn words(&self) -> String {
        let mut words = vec![tr!(
            one: "{count} entry of the activity log was exported.",
            other: "{count} entries of the activity log were exported.",
            count = self.entries
        )];
        words.extend(left_out(self.asked));
        if self.unreadable > 0 {
            words.push(tr!(
                one: "{count} entry cannot be read, and is not in the file.",
                other: "{count} entries cannot be read, and are not in the file.",
                count = self.unreadable
            ));
        }
        words.join(" ")
    }
}

/// What a file of the log does not hold as it is asked for.
#[must_use]
pub fn left_out(asked: ExportParams) -> Option<String> {
    Some(match (asked.values, asked.before_images) {
        (true, true) => return None,
        (false, false) => tr!(
            "The values that were written and the earlier versions of the documents are left out."
        ),
        (true, false) => tr!("The earlier versions of the documents are left out."),
        (false, true) => tr!("The values that were written are left out."),
    })
}

/// Asks where to save, then writes the log there; none when the user cancelled the picker.
pub async fn write_log(
    picker: &dyn FilePicker,
    engine: &Invoker,
    asked: ExportParams,
) -> Result<Option<Exported>, Error> {
    let name = tr!(context: "file name", "firecraft-activity.jsonl");
    let filter = vec![FileFilter {
        label_key: LOG_FILES.english(),
        extensions: vec![wire!("jsonl")],
    }];
    let Some(mut sink) = picker.pick_save(name, filter).await? else {
        return Ok(None);
    };
    let file = engine.call::<Export>(asked).outcome().await?;
    sink.write(file.contents.into_bytes()).await?;
    sink.finish().await?;
    Ok(Some(Exported {
        asked,
        entries: file.entries,
        unreadable: file.unreadable,
    }))
}
