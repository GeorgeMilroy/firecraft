//! The numbers of the shared data views (spec 006, section 8): the limits their rows set, the
//! sizes of their columns, and the units a data value is formatted in. They live here because
//! the source scan of UX-062 allows a literal number nowhere else.

/// The narrowest a column's automatic width or a fixed width may be, in points (UX-201).
pub const COLUMN_MIN: f32 = 64.0;
/// The widest a column's automatic width or a fixed width may be, in points (UX-201).
pub const COLUMN_MAX: f32 = 480.0;
/// The default of `appearance.column_width`, in points (UX-201).
pub const COLUMN_DEFAULT: f32 = 160.0;
/// The width a column is given for the grip that resizes it, in points.
pub const RESIZE_GRIP: f32 = 6.0;

/// A value longer than this many characters is shown cut, with an ellipsis (UX-107).
pub const SHOWN_CHARACTERS: usize = 1_000;
/// How many characters of names a sentence lists: with the longest name in it (SEC-128), the words
/// around the list still have their place in what is drawn of a sentence.
pub const LISTED_CHARACTERS: usize = 400;
/// How many names of a list that a sentence has no room for are shown at each press of its button
/// (SEC-065): a file may bring any number of them, and all are drawn at once.
pub const NAMES_AT_ONCE: usize = 100;
/// A value larger than this many bytes is shown in **Expand value** as the JSON view shows a
/// large value: with a warning, without coloring (UX-107, UX-111).
pub const LARGE_VALUE_BYTES: usize = 1_024 * 1_024;
/// The longest web address that is opened from data, in characters (SEC-032): a question shows all
/// of it, and what is longer nobody reads, nor does every browser take it.
pub const LINK_CHARACTERS: usize = 4_096;
/// The largest text that is checked with every key while it is typed: with dense JSON of this size
/// a key still takes less than 100 ms.
pub const CHECKED_BYTES: usize = 256 * 1_024;
/// How long the user pauses before a text above [`CHECKED_BYTES`] is checked.
pub const CHECK_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);
/// The most field columns a table creates from the loaded rows (FS-022).
pub const FIELD_COLUMNS: usize = 500;
/// The most columns that can be added by their path, and the most that can be split (UX-200,
/// UX-106): each row that arrives is looked through for each of them.
pub const WATCHED_COLUMNS: usize = 100;
/// How many columns the column chooser lists at a time, and from how many on it can be searched
/// (UX-101).
pub const COLUMNS_LISTED: usize = 100;
pub const COLUMNS_SEARCHED: usize = 8;
/// How deep the JSON of a remembered column layout is: a list of columns.
pub const LAYOUT_JSON_DEPTH: usize = 2;
/// How deep the JSON of the path of a panel view is, a list of steps, and the most bytes of it that
/// are kept with a tab (UX-024).
pub const PANELS_JSON_DEPTH: usize = 3;
pub const PANEL_PATH_BYTES: usize = 16_384;
/// The most cells one paste may fill (UX-206).
pub const PASTE_CELLS: usize = 1_000;
/// The longest text one paste may bring (UX-206): what one commit writes at most on Standard, 8 MiB
/// (JOB-261).
pub const PASTE_BYTES: usize = 8 * 1_024 * 1_024;
/// How many leading bytes a bytes value shows in hexadecimal (FS-024).
pub const HEX_PREVIEW_BYTES: usize = 16;
/// How many leading values a vector shows (FS-025).
pub const VECTOR_PREVIEW: usize = 8;
/// The field columns a card of the Compact class shows for Firestore, besides the identifier
/// (FS-021). A service names its own count; this is Firestore's.
pub const CARD_FIELDS: usize = 4;

/// The most characters of one text that count for a column's automatic width (UX-201).
pub const MEASURED_CHARACTERS: usize = 60;
/// The characters a timestamp, a map or an array, a geopoint and a number count for the same.
pub const TIMESTAMP_CHARACTERS: usize = 30;
pub const WIDE_CHARACTERS: usize = 32;
pub const GEOPOINT_CHARACTERS: usize = 24;
pub const NUMBER_CHARACTERS: usize = 10;

/// The most items that stand beside each other in a shared list, and how many of them stay where
/// they are divided.
pub const LIST_WIDTH: usize = 64;
pub const LIST_HALF: usize = LIST_WIDTH / 2;
/// How many documents of a long JSON text are kept written besides those in view, and how many
/// bytes of them.
pub const WRITTEN_KEPT: usize = 8;
pub const WRITTEN_BYTES: usize = 4 * 1_024 * 1_024;
/// How much of a page is taken in before the interface goes on, in documents and in bytes of
/// their JSON.
pub const TAKEN_AT_ONCE: usize = 64;

/// How many databases are listed at once where the targets of a query are chosen: more are looked
/// for by name.
pub const LISTED_TARGETS: usize = 60;

/// How many saved queries of a file are listed before they are brought in, how many of its
/// connections are asked about, and how many connections each of these can be (FS-058).
pub const LISTED_IMPORTS: usize = 50;
pub const LISTED_UNSURE: usize = 10;
pub const LISTED_CANDIDATES: usize = 20;
pub const TAKEN_BYTES: usize = 256 * 1_024;
/// How many changes, and how many bytes of documents, a collection, or all targets of a result
/// together, remember since the first page was read, to show them again on the pages that are read at
/// that time.
pub const REMEMBERED_CHANGES: usize = 1_000;
pub const REMEMBERED_CHANGE_BYTES: usize = 8 * 1_024 * 1_024;
/// How many documents that others took the place of are let go before the interface goes on.
pub const LET_GO_AT_ONCE: usize = 1_000;

/// The most bytes the Typed JSON of one document may take: a document is at most 16 MiB in any
/// edition, and its JSON a few times that.
pub const DOCUMENT_JSON_BYTES: usize = 128 * 1_024 * 1_024;
/// A document is near its size limit from this part of it, as a numerator and a denominator
/// (FS-029).
pub const NEAR_LIMIT: [u64; 2] = [9, 10];
/// How many times the items already loaded a user agrees to at once (PRD-015).
pub const AGREED_GROWTH: u64 = 2;

/// The shortest length `appearance.id_length` may shorten an identifier to (UX-212).
pub const ID_LENGTH_MIN: u8 = 8;
/// The longest length `appearance.id_length` may shorten an identifier to (UX-212).
pub const ID_LENGTH_MAX: u8 = 40;
/// The most fraction digits `appearance.fraction_digits` may fix (UX-212).
pub const FRACTION_DIGITS_MAX: u8 = 6;

/// Digits in one group when the digits of a data value are grouped (UX-212).
pub const DIGIT_GROUP: usize = 3;
/// One of a binary unit of size in the next smaller one (ARC-094).
pub const BINARY_STEP: u64 = 1_024;
/// The binary units of size that are written.
pub const KIB: u64 = BINARY_STEP;
pub const MIB: u64 = KIB * BINARY_STEP;
pub const GIB: u64 = MIB * BINARY_STEP;
/// What the digit after the separator of a size counts.
pub const TENTHS: u64 = 10;
/// Nanoseconds in a microsecond, and microseconds in a millisecond.
pub const NANOS_PER_MICRO: u32 = 1_000;
pub const MICROS_PER_MILLI: u32 = 1_000;
/// Milliseconds in a second.
pub const MILLIS_PER_SECOND: i64 = 1_000;
/// Seconds in a minute.
pub const MINUTE_SECONDS: i64 = 60;
/// Minutes in a degree and seconds in a minute of arc, for degrees, minutes and seconds.
pub const ARC_MINUTES: f64 = 60.0;
/// The width of a year, a month and the other fields of a timestamp pattern, in digits.
pub const YEAR_DIGITS: usize = 4;
pub const FIELD_DIGITS: usize = 2;
pub const MILLI_DIGITS: usize = 3;
pub const MICRO_DIGITS: usize = 6;

/// The deepest JSON a pasted map, array or vector may have: Typed JSON wraps a value of the
/// deepest nesting Firestore allows in at most one object per level (FS-083).
pub const PASTE_JSON_DEPTH: usize = firecraft_model::firestore::MAX_NESTING * 2 + 2;

/// The rows a page key moves the focus by when the view has not been drawn yet.
pub const PAGE_ROWS: usize = 10;

/// The most rows of the first page whose values set the automatic widths of the columns
/// (UX-201): the largest page FS-009 allows.
pub const FIRST_PAGE_ROWS: usize = 1_000;

/// The tallest the scrolling area of **Expand value** and of the paste refusal's list grows,
/// in points.
pub const POPOVER_HEIGHT: f32 = 320.0;

/// The width of the edge that marks a selected row, besides its color (UX-080).
pub const SELECTED_EDGE: f32 = 3.0;

/// The letters of the offset in a timestamp pattern, `XXX` (UX-212).
pub const OFFSET_LETTERS: usize = 3;

/// The code point ranges, inclusive, of the right-to-left scripts: the blocks of Hebrew, Arabic, Syriac, Thaana, NKo,
/// Samaritan, Mandaic and the other right-to-left scripts, and their presentation forms.
pub const RIGHT_TO_LEFT: &[(u32, u32)] = &[
    (0x0590, 0x08FF),
    (0xFB1D, 0xFDFF),
    (0xFE70, 0xFEFE),
    (0x10800, 0x10FFF),
    (0x1E800, 0x1EFFF),
];

/// The code point ranges, inclusive, of the combining marks of Script Inherited or Common: the combining
/// diacritical marks, their extensions and supplement, those for symbols, the half marks and
/// the variation selectors.
pub const INHERITED_MARKS: &[(u32, u32)] = &[
    (0x0300, 0x036F),
    (0x1AB0, 0x1AFF),
    (0x1DC0, 0x1DFF),
    (0x20D0, 0x20FF),
    (0xFE00, 0xFE0F),
    (0xFE20, 0xFE2F),
    (0xE0100, 0xE01EF),
];

/// The code point ranges, inclusive, of the combining marks of the scripts other than Latin, Greek, Cyrillic,
/// Common and Inherited: the vowel signs and marks of the Indic, South-East Asian and other
/// scripts that build syllables from them, and the Hebrew and Arabic points.
pub const SCRIPT_MARKS: &[(u32, u32)] = &[
    (0x0591, 0x05C7),
    (0x0610, 0x061A),
    (0x064B, 0x065F),
    (0x0670, 0x0670),
    (0x06D6, 0x06ED),
    (0x0900, 0x0903),
    (0x093A, 0x094F),
    (0x0951, 0x0957),
    (0x0962, 0x0963),
    (0x0981, 0x0983),
    (0x09BC, 0x09D7),
    (0x0A01, 0x0A03),
    (0x0A3C, 0x0A51),
    (0x0A81, 0x0A83),
    (0x0ABC, 0x0ACD),
    (0x0B01, 0x0B03),
    (0x0B3C, 0x0B57),
    (0x0B82, 0x0B82),
    (0x0BBE, 0x0BCD),
    (0x0C00, 0x0C04),
    (0x0C3E, 0x0C56),
    (0x0C81, 0x0C83),
    (0x0CBC, 0x0CD6),
    (0x0D00, 0x0D03),
    (0x0D3B, 0x0D57),
    (0x0E31, 0x0E31),
    (0x0E34, 0x0E3A),
    (0x0E47, 0x0E4E),
    (0x0EB1, 0x0EB1),
    (0x0EB4, 0x0EBC),
    (0x0EC8, 0x0ECE),
    (0x0F18, 0x0F19),
    (0x0F71, 0x0F84),
    (0x102B, 0x103E),
    (0x17B4, 0x17D3),
    (0x3099, 0x309A),
];

/// The code point ranges, inclusive, of Script Latin, Greek, Cyrillic and Common, by block:
/// a base a mark of Script Inherited may follow without the value being marked (UX-066).
pub const SIMPLE_SCRIPTS: &[(u32, u32)] = &[
    (0x0000, 0x02FF),
    (0x0370, 0x052F),
    (0x1C80, 0x1C8F),
    (0x1D00, 0x1DBF),
    (0x1E00, 0x2BFF),
    (0x2C60, 0x2C7F),
    (0x2DE0, 0x2E7F),
    (0xA640, 0xA69F),
    (0xA700, 0xA7FF),
    (0xAB30, 0xAB6F),
    (0xFF00, 0xFF20),
];

// ----- The tree view (UX-110, UX-208, UX-209) ------------------------------------------------

/// How far each level of the tree is indented, in points.
pub const TREE_INDENT: f32 = 16.0;
/// The narrowest the tree's name column may be, by its automatic width or by dragging, in
/// points (UX-208).
pub const TREE_NAME_MIN: f32 = 96.0;
/// The widest the tree's name column's automatic width or a drag makes it, in points.
pub const TREE_NAME_MAX: f32 = 640.0;
/// How many nodes of the tree, from the first, set the name column's automatic width.
pub const TREE_MEASURED_NODES: usize = 1_000;
/// The default of `behavior.expand_all_requests` (UX-208).
pub const EXPAND_ALL_REQUESTS: u32 = firecraft_engine::firestore::DEFAULT_EXPAND_ALL_REQUESTS;
/// The least `behavior.expand_all_requests` may be.
pub const EXPAND_ALL_REQUESTS_MIN: u32 = *firecraft_engine::firestore::EXPAND_ALL_REQUESTS.start();
/// The most `behavior.expand_all_requests` may be.
pub const EXPAND_ALL_REQUESTS_MAX: u32 = *firecraft_engine::firestore::EXPAND_ALL_REQUESTS.end();

// ----- The JSON view and editor, the typed editors and the difference view (UX-111 to UX-114,
// UX-216, FS-081 to FS-086, FS-220) -------------------------------------------------------------

/// The most cells (lines of the first text times lines of the second) a line-by-line
/// comparison fills to find the longest common sequence; beyond it the lines that differ are
/// listed as removed and added (UX-114).
pub const TEXT_DIFF_CELLS: usize = 4_000_000;
/// The share of a side-by-side difference's row given to the field's path.
pub const DIFF_PATH_SHARE: f32 = 0.3;
/// The narrowest a difference view may be and still set two versions side by side, in points.
pub const DIFF_SIDE_BY_SIDE_MIN: f32 = 560.0;
/// How many lines that are the same are shown before and after a difference.
pub const DIFF_LINES_AROUND: usize = 3;
/// How many characters are shown of a line of a comparison.
pub const DIFF_LINE_SHOWN: usize = 1_000;
/// How many of them stand before the first place where a long line differs.
pub const DIFF_LINE_BEFORE: usize = 60;
/// The width of the column of line numbers, in points.
pub const LINE_NUMBER_WIDTH: f32 = 56.0;
/// The largest text the JSON editor reads, as a multiple of the edition's largest document:
/// Typed JSON writes bytes in base64 and adds markers and indentation, so a document within its
/// limit is written in a few times its size.
pub const JSON_TEXT_PER_DOCUMENT_BYTE: usize = 4;
/// The largest file that is loaded into the editor of a document of a Standard database, in bytes,
/// and the same for an Enterprise one (FS-221).
pub const DOCUMENT_FILE_STANDARD: usize = 16 * 1_024 * 1_024;
pub const DOCUMENT_FILE_ENTERPRISE: usize = 64 * 1_024 * 1_024;
/// The steps in such a file above the fields of its document: `documents`, the number of the
/// document in it, and its `data`.
pub const FILE_STEPS_ABOVE_FIELDS: usize = 3;
/// The numbers of digits after the decimal separator that Settings offers (UX-212).
pub const FRACTION_DIGITS: [u8; 7] = [0, 1, 2, 3, 4, 5, 6];
/// The hexadecimal digits of a `\u` escape.
pub const UNICODE_ESCAPE_DIGITS: usize = 4;
/// A document at this share of its edition's limit, or more, is warned of (FS-029).
pub const SIZE_WARNING_SHARE: f64 = 0.9;
/// The width of the gutter that holds a line's fold toggle, in points.
pub const FOLD_GUTTER: f32 = 20.0;
/// The tallest the JSON editor's text area grows before it scrolls, in rows.
pub const JSON_EDITOR_ROWS: usize = 24;
/// The tallest a string's editor grows before it scrolls, in rows.
pub const STRING_EDITOR_ROWS: usize = 6;
/// The indentation of a nested value in the typed editors, in points.
pub const NESTED_INDENT: f32 = 16.0;
/// Percent, for a size's share of its limit.
pub const PERCENT: f64 = 100.0;
/// The width of a typed editor's field for a long text (a timestamp, a path, bytes), in points,
/// when there is room for it.
pub const WIDE_FIELD_WIDTH: f32 = 360.0;

/// How many field paths of the loaded documents are known for completing one (FS-054).
pub const KNOWN_FIELDS: usize = 2_000;
/// How many of them are offered at a time.
pub const OFFERED_FIELDS: usize = 8;

// ----- Changing documents (UX-114, FS-302, JOB-132, JOB-260) ------------------------------------

/// How many documents are read at a time after an undo.
pub const READ_AGAIN_AT_A_TIME: usize = 8;
/// How many documents are compared in a question before more are asked for.
pub const COMPARED_DOCUMENTS: usize = 20;
/// How many entries of the log are read at a time, and at most when it is read again (JOB-121).
pub const ACTIVITY_PAGE: usize = 100;
pub const ACTIVITY_PAGE_MOST: usize = 200;
/// How long after a letter the log is searched, unless another one comes.
pub const ACTIVITY_TYPING: std::time::Duration = std::time::Duration::from_millis(250);
/// How long after a change the log is read again, with every other change of that time.
pub const ACTIVITY_CHANGES: std::time::Duration = std::time::Duration::from_millis(150);
/// How many root collections of a database are counted by themselves, where that is on (FS-202).
pub const AUTOMATIC_COUNTS: usize = 50;
/// How many of them are counted at the same time.
pub const AUTOMATIC_COUNTS_AT_ONCE: usize = 4;
/// How long a query stays unchanged before its documents are counted by themselves (FS-202).
pub const AUTOMATIC_COUNT_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);
/// The longest text that a path is searched for, in characters.
pub const ACTIVITY_SEARCH: usize = 256;
/// The unit of the times that are listed alone.
pub const ACTIVITY_DAY: std::time::Duration = std::time::Duration::from_hours(24);
/// The days of the times that are listed alone, beside one.
pub const ACTIVITY_WEEK_DAYS: u32 = 7;
pub const ACTIVITY_MONTH_DAYS: u32 = 30;
/// How many characters of a document are shown as the log keeps it.
pub const KEPT_TEXT: usize = 6_000;
/// How many undoes in a row are followed to tell what undoing one is.
pub const UNDOES_FOLLOWED: usize = 100;
/// How many of the newest changes of the session can be undone from here (FS-302).
pub const KEPT_CHANGES: usize = 100;
/// How many characters a text can have and still be compared whole.
pub const COMPARED_WHOLE: usize = 600;
/// How much of a longer one is shown before, and after, a place that differs, in characters.
pub const COMPARED_BEFORE: usize = 100;
pub const COMPARED_AFTER: usize = 300;
/// Places that differ with no more equal characters between them than this are one.
pub const PLACES_JOINED: usize = 8;
/// The longest edit script that is looked for to tell places apart, in characters.
pub const PLACES_EDITS: usize = 200;
/// How many characters are compared for it at most.
pub const PLACES_WORK: usize = 2_000_000;
/// The diagonals that such a script can reach, with one more on each side.
pub const PLACES_DIAGONALS: usize = PLACES_EDITS * 2 + 3;
/// The diagonals that one step of it can reach are this far apart.
pub const PLACES_DIAGONAL_STEP: isize = 2;
/// How many characters of a refused segment of a path are named.
pub const NAMED_SEGMENT: usize = 40;

// ----- Find (UX-108) ---------------------------------------------------------------------------

/// How much text is searched at a time, in bytes, before the interface goes on.
pub const FIND_SLICE_BYTES: usize = 128 * 1024;
/// What it costs to write one short text, counted as so many bytes of a long one.
pub const FIND_PART_BYTES: usize = 32;
/// How many matches are kept.
pub const FIND_MATCHES: usize = 1_000_000;
/// The longest text that is searched for, in characters.
pub const FIND_TEXT: usize = 1_000;
/// How long the interface has for itself between two slices.
pub const FIND_PAUSE: std::time::Duration = std::time::Duration::from_millis(1);
/// The most matches of one line that are framed one by one; with more the line is framed.
pub const FIND_FRAMES: usize = 100;

/// The most characters of a collection's ID in the name that is suggested for a query's file, and
/// the most reasons that are said of a file that cannot be read (FS-214).
pub const FILE_NAME_CHARACTERS: usize = 60;
pub const FILE_REASONS: usize = 3;

/// By how many columns rows are sorted at most (UX-202).
pub const MAX_SORT_KEYS: usize = 10;

/// How much of a wrong path the error of a record preview repeats, in characters.
pub const PREVIEW_ERROR_CHARACTERS: usize = 40;

/// The most numbers that are tried for the name of a query that is saved in one step (FS-213).
pub const NAME_NUMBERS: u32 = 200;
