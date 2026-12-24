//! `appearance.record_preview` (UX-209): what a collapsed record of a tree shows on its line,
//! where no choice was made for its resource pattern. The interface keeps the choice of a pattern
//! in the same form.

use std::fmt;

use firecraft_model::firestore::FieldPath;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most fields that a preview shows.
pub const MAX_PREVIEW_FIELDS: usize = 50;
/// The most characters of a field path, and of a template.
pub const MAX_PREVIEW_CHARS: usize = 2_000;

/// What a collapsed record shows on its line.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordPreview {
    /// Nothing of its values.
    #[default]
    None,
    /// The whole record, cut.
    Whole,
    /// These fields, by their paths in the form of UX-200.
    Fields(Vec<String>),
    /// A template (UX-210).
    Template(String),
}

/// Paths and templates name fields of the user's data (SEC-091).
impl fmt::Debug for RecordPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Whole => "Whole",
            Self::Fields(_) => "Fields(..)",
            Self::Template(_) => "Template(..)",
        })
    }
}

impl RecordPreview {
    /// Whether it holds no more than a preview may, and every path is one. Whether a template
    /// parses is said where it is written.
    #[must_use]
    pub fn fits(&self) -> bool {
        let bounded = |text: &str| text.chars().nth(MAX_PREVIEW_CHARS).is_none();
        match self {
            Self::None | Self::Whole => true,
            Self::Fields(paths) => {
                (1..=MAX_PREVIEW_FIELDS).contains(&paths.len())
                    && paths
                        .iter()
                        .all(|path| bounded(path) && FieldPath::parse(path).is_ok())
            }
            Self::Template(text) => !text.is_empty() && bounded(text),
        }
    }
}
