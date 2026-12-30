//! Design tokens (spec 006, section 6): the one place in the interface that holds literal colors,
//! sizes, spacings, radii, durations and type sizes (UX-062). Everything else refers to these
//! names, and `tests/source_rules.rs` of `firecraft-ui` fails on a literal anywhere else.
//!
//! The values are the brand guidelines' (`brand/FireCraft-Brand.pdf`), corrected where the
//! contrast test (UX-064) failed them; [`color`] lists each correction. [`contrast`] holds the table of foreground and
//! background pairs that the contrast test checks and the documentation shows.

pub mod color;
pub mod contrast;
pub mod data;
pub mod workbench;

use core::time::Duration;

/// Spacing scale, in points: 2 · 4 · 8 · 12 · 16 · 24 · 32 · 48.
pub mod space {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
    pub const XXXL: f32 = 48.0;
}

/// Corner radii, in points.
pub mod radius {
    /// Rows and chips.
    pub const ROW: u8 = 4;
    /// Controls.
    pub const CONTROL: u8 = 8;
    /// Cards and dialogs.
    pub const CARD: u8 = 12;
    /// A pill: switches and the switch knob. Large enough for any control height.
    pub const PILL: u8 = 255;
}

/// Control heights, in points.
pub mod control {
    pub const COMPACT: f32 = 24.0;
    pub const REGULAR: f32 = 32.0;
    pub const LARGE: f32 = 40.0;
}

/// Row heights, in points.
pub mod row {
    pub const COMPACT: f32 = 24.0;
    pub const COMFORTABLE: f32 = 32.0;
}

/// Icon sizes, in points.
pub mod icon {
    pub const XS: f32 = 14.0;
    pub const S: f32 = 16.0;
    pub const M: f32 = 20.0;
    pub const L: f32 = 24.0;
}

/// Minimum pointer targets (UX-126, UX-044).
pub mod target {
    /// With a mouse or another fine pointer.
    pub const FINE: f32 = 24.0;
    /// With touch or another coarse pointer.
    pub const COARSE: f32 = 44.0;
}

/// Type scale (spec 006: "Type (points)").
pub mod text {
    pub const DISPLAY: f32 = 32.0;
    pub const TITLE: f32 = 20.0;
    pub const HEADING: f32 = 16.0;
    pub const BODY: f32 = 16.0;
    pub const BUTTON: f32 = 14.0;
    pub const SMALL: f32 = 14.0;
    pub const CAPTION: f32 = 12.0;
    pub const MONO: f32 = 14.0;
    pub const MONO_SMALL: f32 = 12.0;
    /// Line height of wrapped text, as a multiple of its size.
    pub const LINE_HEIGHT: f32 = 1.5;
    /// The `wght` axis value of bold text.
    pub const WEIGHT_BOLD: f32 = 700.0;
    /// The OpenType tag of the weight axis of a variable font.
    pub const WEIGHT_AXIS: [u8; 4] = *b"wght";
    /// Width of a text field or select that has no better width from its context.
    pub const FIELD_WIDTH: f32 = 240.0;
    /// Width of a number field.
    pub const NUMBER_FIELD_WIDTH: f32 = 120.0;
    /// Rows of a text area or code field.
    pub const AREA_ROWS: usize = 4;
    /// Most rows a text area asks for, whatever the caller passes: enough for any screen, and
    /// a bound that keeps a hostile count from asking for an endless field.
    pub const AREA_ROWS_MAX: usize = 48;
    /// Widest a dialog, tooltip or toast lets text run before it wraps.
    pub const MEASURE: f32 = 360.0;
}

/// Motion (spec 006: "Motion"): durations of transitions, which ease out.
pub mod motion {
    use core::time::Duration;

    /// Standard transitions: hover, focus, selection.
    pub const STANDARD: Duration = Duration::from_millis(120);
    /// Panels and dialogs.
    pub const PANEL: Duration = Duration::from_millis(200);
    /// One turn of the busy spinner, which is a state indicator rather than a transition.
    pub const SPINNER_TURN: Duration = Duration::from_millis(900);
}

/// The focus ring (spec 006: "2 points in accent, offset 2 points, never clipped").
pub mod focus {
    pub const WIDTH: f32 = 2.0;
    pub const OFFSET: f32 = 2.0;
    /// How many extra frames the ring asks for while it waits to give focus back to a control a
    /// modal still covers (see the `focus` module of `firecraft-ui`).
    pub const GIVE_BACK_RETRIES: u8 = 2;
}

/// Strokes, in points.
pub mod stroke {
    /// Dividers and control edges.
    pub const HAIRLINE: f32 = 1.0;
    /// Checkmarks and other drawn marks inside controls.
    pub const MARK: f32 = 2.0;
    /// The colored stripe that marks an environment or status on a chip or banner.
    pub const STRIPE: f32 = 3.0;
}

/// Proportions used to draw parts of components, relative to the part's own size.
pub mod shape {
    /// Half of a length, to center or to find a radius.
    pub const HALF: f32 = 0.5;
    /// Width of a switch track relative to its height.
    pub const SWITCH_ASPECT: f32 = 1.75;
    /// Height of a switch track relative to the control height.
    pub const SWITCH_HEIGHT: f32 = 0.625;
    /// Inset of the switch knob, relative to the track height.
    pub const SWITCH_KNOB_INSET: f32 = 0.125;
    /// Height of a progress bar track.
    pub const PROGRESS_HEIGHT: f32 = 6.0;
    /// Width of the indeterminate progress segment, relative to the track.
    pub const PROGRESS_SEGMENT: f32 = 0.3;
    /// Length of the dashes, and of the gaps between them, that fill an indeterminate progress
    /// track while motion is reduced, in points. A dashed track over the whole width cannot be
    /// mistaken for a share done.
    pub const PROGRESS_DASH: f32 = 6.0;
    /// Height of a skeleton line, relative to the row height.
    pub const SKELETON_LINE: f32 = 0.5;
    /// Widths of the skeleton lines of one row, relative to the available width.
    pub const SKELETON_WIDTHS: [f32; 3] = [0.22, 0.48, 0.16];
    /// Width of a splitter's grab area, in points (its line is a hairline).
    pub const SPLITTER_GRAB: f32 = 8.0;
    /// Points a splitter moves per arrow key press, and with Shift held.
    pub const SPLITTER_STEP: f32 = 8.0;
    pub const SPLITTER_STEP_LARGE: f32 = 64.0;
    /// The arc of the spinner, as a fraction of a full turn.
    pub const SPINNER_ARC: f32 = 0.7;
    /// Width of the dialog relative to the viewport below the Medium class.
    pub const SHEET_WIDTH: f32 = 1.0;
    /// Widest a dialog grows.
    pub const DIALOG_MAX_WIDTH: f32 = 480.0;
    /// Widest the peek overlay grows.
    pub const PEEK_MAX_WIDTH: f32 = 560.0;
    /// Width of a menu.
    pub const MENU_WIDTH: f32 = 220.0;
    /// Width of the connection switcher's menu, which holds a name and a project ID side by
    /// side; a narrower window gives it what it has.
    pub const SWITCHER_WIDTH: f32 = 400.0;
    /// Width of the label column of a key-value list.
    pub const KEY_COLUMN: f32 = 120.0;
    /// Share of the theme's text color mixed into a filled control's fill under the pointer,
    /// which lightens it in the dark theme and darkens it in the light one.
    pub const HOVER_MIX: f32 = 0.12;
    /// Share of black mixed into a filled control's fill while it is pressed, so a press always
    /// reads as darker. Its ink keeps 4.5:1 on the result (the contrast test).
    pub const PRESS_MIX: f32 = 0.12;
    /// Share of `accent-fill` in the `selected` fill, dark and light (spec 006 color table).
    pub const SELECTED_MIX_DARK: f32 = 0.14;
    pub const SELECTED_MIX_LIGHT: f32 = 0.3;
    /// Share of a status color in the background of a banner or chip that carries the status.
    pub const STATUS_TINT: f32 = 0.14;
    /// Opacity of the backdrop behind a dialog.
    pub const BACKDROP_ALPHA: u8 = 140;
}

/// Sizes of the parts that `firecraft-gui` draws itself, in points.
pub mod part {
    /// The widest a tooltip runs before its text wraps.
    pub const TOOLTIP: f32 = 280.0;
    /// The widest a toast grows.
    pub const TOAST: f32 = 360.0;
    /// The tallest a list that opens over the view grows before it scrolls.
    pub const LIST_HEIGHT: f32 = 320.0;
    /// The narrowest and the widest a tab is drawn.
    pub const TAB: [f32; 2] = [96.0, 208.0];
    /// The width of the grip at a table column's edge.
    pub const GRIP: f32 = 8.0;
    /// The thickness of a scroll bar's thumb, and the shortest it gets. The bar itself is as
    /// wide as a pointer target (UX-126).
    pub const SCROLL_THUMB: [f32; 2] = [6.0, 28.0];
    /// The switch's track.
    pub const SWITCH: [f32; 2] = [32.0, 18.0];
    /// The box of a checkbox or a radio button.
    pub const MARK: f32 = 16.0;
    /// The dot in a radio button, and the dot of a tag.
    pub const DOT: [f32; 2] = [8.0, 6.0];
    /// The height of a tag.
    pub const TAG: f32 = 20.0;
    /// The tile that carries a project's mark, and the brand mark in the top bar.
    pub const TILE: f32 = 28.0;
    pub const BRAND: f32 = 20.0;
    /// The widest a page of grouped settings and facts grows, such as a connection's overview.
    pub const LIST_COLUMN: f32 = 760.0;
    /// The share of black in a quiet control being pressed, whose ink may be the danger color.
    pub const QUIET_PRESS_MIX: f32 = 0.06;
    /// How wide a character is in the monospace face, and in the interface face on average, as a
    /// part of the size of the text.
    pub const MONO_ADVANCE: f32 = 0.62;
    pub const SANS_ADVANCE: f32 = 0.55;
    /// The opacity of the wash behind selected text.
    pub const WASH: f32 = 0.35;
}

/// The numbers of the connection colours `connection-1` to `connection-8` (CON-112), as the
/// engine stores them.
pub const CONNECTION_COLOURS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];

/// Interface scale (UX-068): 80% to 200%, in steps of 10%.
pub mod scale {
    pub const MIN: f32 = 0.8;
    pub const MAX: f32 = 2.0;
    pub const STEP: f32 = 0.1;
    pub const DEFAULT: f32 = 1.0;
}

/// Responsive classes (spec 006, section 5): the lower bound of each class, in points.
pub mod breakpoint {
    pub const MEDIUM: f32 = 640.0;
    pub const EXPANDED: f32 = 1024.0;
    pub const WIDE: f32 = 1440.0;
    /// The narrowest width the interface must work at (UX-042).
    pub const NARROWEST: f32 = 360.0;
    /// The lowest height the desktop window may be made, in layout points: the top bar, the
    /// status bar and the Compact class's bottom bar take 132 of it, which leaves the workspace
    /// or a side page 188 points, room for several rows, scrolling for the rest. 360 would be
    /// 720 screen points at an interface scale of 200%, more than a 1366 by 768 screen has once
    /// the title bar and the taskbar are taken off.
    pub const SHORTEST: f32 = 320.0;
    /// Below this height a tab gives its room to the documents (UX-042): what its bars offer is in
    /// its menu then. The bars of a narrow window take 270 points of it, which leaves 210, more
    /// than a card and a half.
    pub const LOW: f32 = 480.0;
}

/// The window on the screen of a desktop.
pub mod desktop_window {
    /// What the title bar and the borders of Windows take around the place that a window is given,
    /// on the left and the right each, and above and below it each, in points: the toolkit puts
    /// half of their width and of their height, 16 by 39 points in all, on either side.
    pub const AROUND_ON_WINDOWS: [f32; 2] = [8.0, 20.0];
}

/// The application shell's regions (spec 006, section 3), in points.
pub mod shell {
    /// The top bar's height.
    pub const TOP_BAR: f32 = 48.0;
    /// The status bar's height.
    pub const STATUS_BAR: f32 = 28.0;
    /// The rail's width beside the workspace.
    pub const RAIL: f32 = 56.0;
    /// The rail's height as the bottom bar of the Compact class.
    pub const BOTTOM_BAR: f32 = 56.0;
    /// The navigator's width until the user drags it.
    pub const NAVIGATOR: f32 = 260.0;
    /// The inspector's width until the user drags it.
    pub const INSPECTOR: f32 = 300.0;
    /// The narrowest a side region may be dragged.
    pub const SIDE_MIN: f32 = 200.0;
    /// The widest a side region may be dragged, as a share of the layout width.
    pub const SIDE_MAX_SHARE: f32 = 0.4;
    /// The widest the details of a document may be dragged, as a share of their pane.
    pub const INSPECTOR_MAX_SHARE: f32 = 0.6;
    /// How wide a panel of the panel view is until the user drags its edge, and the widest it can be
    /// dragged (UX-214).
    pub const PANEL: f32 = 260.0;
    pub const PANEL_MAX: f32 = 640.0;
    /// The widest a column of reading text and settings grows in the workspace.
    pub const COLUMN: f32 = 720.0;
    /// How much of a commit hash About shows.
    pub const SHORT_HASH: usize = 12;
    /// How many lines the diagnostics bundle shows before it scrolls (ARC-082).
    pub const DIAGNOSTIC_ROWS: usize = 12;
}

/// The workspace's tabs and panes (UX-021 to UX-023, UX-308, section 10).
pub mod workspace {
    /// The most entries a tab's back and forward history holds, the resource shown included
    /// (UX-023).
    pub const HISTORY: usize = 50;
    /// How many closed tabs **Recently closed** keeps, the most recent first (UX-308).
    pub const RECENTLY_CLOSED: usize = 20;
    /// How many runs of queries a tab lists before the user asks for more.
    pub const RUNS_LISTED: usize = 50;
    /// The most panes the window is split into (UX-022).
    pub const MAX_PANES: usize = 4;
    /// The narrowest and the lowest a pane is made, tab bar included, in points (UX-022).
    pub const PANE_MIN_WIDTH: f32 = 240.0;
    pub const PANE_MIN_HEIGHT: f32 = 160.0;
    /// Where a new split divides the pane it splits: in the middle.
    pub const SPLIT_RATIO: f32 = 0.5;
    /// The tabs that `Mod+1` to `Mod+8` go to; `Mod+9` goes to the last (section 10).
    pub const NUMBERED_TABS: usize = 8;
    /// The widest a workspace tab's title is drawn before it is cut short, in points; its
    /// accessible name stays whole.
    pub const TAB_TITLE_MAX: f32 = 200.0;
    /// The least time between two saves of the open tabs (UX-024).
    pub const SESSION_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);
    /// How the record of the open tabs writes the ratio of a split: in ten-thousandths.
    pub const RATIO_WHOLE: f32 = 10_000.0;
    /// How long closing the app waits at most for a query that just ran to say which entry of
    /// the history it became (UX-024).
    pub const LAST_RUN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
    /// The bounds of the record of the open tabs (UX-024): how many it holds, the longest path or
    /// other text of one in bytes, and the most segments of a path in Firestore. They are beyond
    /// what a user opens, and none is saved beyond them.
    pub const RESTORED_TABS: usize = 500;
    pub const RESTORED_TEXT: usize = 8_192;
    pub const RESTORED_SEGMENTS: usize = 200;
    /// The most parts of a path that its bar shows before the last one; the others are in a menu.
    pub const TRAIL_PARTS: usize = 6;

    /// The same in a bar of the Expanded class, which its view's own controls share.
    pub const SOME_PARTS: usize = 3;

    /// The same in a bar of the Medium class: the database and the one above the place.
    pub const FEW_PARTS: usize = 2;

    /// The letters of an ID that is never cut in the path: less of it would tell nothing.
    pub const SHORT_ID: usize = 9;
    /// How often the open tabs are sent to be saved before that is left to their next change.
    pub const SESSION_TRIES: u8 = 3;
    /// The most characters a custom tab title keeps (UX-307).
    pub const TITLE_CHARACTERS: usize = 120;
}

/// The numbers that fields of Settings take; a test holds them equal to the engine's.
pub mod settings {
    use std::ops::RangeInclusive;

    /// A port of this computer.
    pub const PORTS: RangeInclusive<u32> = 1..=65_535;
    /// The points columns of a fixed width take.
    pub const COLUMN_WIDTHS: RangeInclusive<u32> = 64..=480;
    /// How often a request is sent in all.
    pub const ATTEMPTS: RangeInclusive<u32> = 1..=10;
    /// The days a kind of local history is kept.
    pub const KEPT_DAYS: RangeInclusive<u32> = 1..=365;
    /// The queries kept in the history of a database.
    pub const KEPT_QUERIES: RangeInclusive<u32> = 10..=1_000;
    /// The seconds a toast stays that offers nothing to do.
    pub const TOAST_SECONDS: RangeInclusive<u32> = 4..=30;
    /// The mebibytes the activity log takes, with what Undo needs.
    pub const ACTIVITY_MIB: RangeInclusive<u32> = 10..=10_000;
    /// The items one change keeps for Undo.
    pub const CAPTURE_ITEMS: RangeInclusive<u32> = 1..=10_000;
    /// The mebibytes one change keeps for Undo.
    pub const CAPTURE_MIB: RangeInclusive<u32> = 1..=1_024;
    /// The mebibytes the saved data is kept under.
    pub const SIZE_MIB: RangeInclusive<u32> = 64..=1_048_576;
    /// How many times what one change keeps has to go into the saved data.
    pub const CAPTURES: u32 = 2;
}

/// The queries that are written and those that were run.
pub mod query {
    /// The most characters of a field that the name of its asked value takes over.
    pub const NAME_CHARACTERS: usize = 40;
    /// The most characters of one value in the line that tells a query.
    pub const VALUE_CHARACTERS: usize = 32;
    /// The most characters of that line.
    pub const LINE_CHARACTERS: usize = 160;
}

/// The command palette's ranking (UX-025) and what the app remembers of recent use.
pub mod palette {
    /// How many entries the palette remembers as recently used.
    pub const RECENT: usize = 8;
    /// How many runs of queries the palette offers, the newest ones.
    pub const RUNS: usize = 30;
    /// A matched character right after the one before it.
    pub const RUN: i32 = 4;
    /// A matched character at the start of a word.
    pub const WORD_START: i32 = 3;
    /// The most a late start of the match costs, in characters.
    pub const LATE_START: usize = 20;
    /// What a match in an entry's kind, not its name, costs.
    pub const KIND_ONLY: i32 = 10;
    /// How many distinct errors the diagnostics bundle counts (ARC-082).
    pub const RECENT_ERRORS: usize = 20;
}

/// Widths at which every screen is snapshotted (UX-046), in points.
pub const SNAPSHOT_WIDTHS: [f32; 4] = [360.0, 800.0, 1280.0, 1920.0];

/// Elevation (spec 006: two levels, popover and dialog). The shadow colors are in [`color`].
pub mod elevation {
    /// Offset, blur and spread of the popover shadow, in points.
    pub const POPOVER_OFFSET: [i8; 2] = [0, 4];
    pub const POPOVER_BLUR: u8 = 12;
    /// Offset, blur and spread of the dialog shadow.
    pub const DIALOG_OFFSET: [i8; 2] = [0, 8];
    pub const DIALOG_BLUR: u8 = 24;
    pub const SPREAD: u8 = 0;
}

/// How long a toast stays when it offers nothing to undo. One with Undo waits for the user
/// (UX-130 sets at least ten seconds; the toast component itself never times out).
pub const TOAST_DURATION: Duration = Duration::from_secs(6);

/// A list of connections offers search once it holds more than this many entries: Home and
/// the connection switcher (UX-003, UX-364).
pub const SEARCH_ABOVE: usize = 8;

/// The most characters of a file's name, as the system gives it, that the interface shows or
/// speaks before an ellipsis: a name fills a dialog's title or one line of a message, and the
/// rest of the sentence stays in view (SEC-128).
pub const FILE_NAME_CHARACTERS: usize = 80;

/// How many skeleton rows a loading placeholder shows.
pub const SKELETON_ROWS: usize = 3;

/// Most skeleton rows a placeholder draws, whatever the caller asks for: a screenful at the
/// compact density on a tall display, and a bound on the work of one frame.
pub const SKELETON_ROWS_MAX: usize = 64;

/// Tooltip delay before a hover tooltip shows, in seconds. Keyboard focus shows it at once.
pub const TOOLTIP_DELAY: f32 = 0.5;

/// Points along the spinner arc; enough for a smooth curve at the largest icon size.
pub const SPINNER_POINTS: usize = 24;

/// A fraction shown as a percentage is multiplied by this.
pub const PERCENT: f32 = 100.0;

/// The units dates and times are shown in (ARC-072): how a 12-hour clock counts, and how long
/// ago something happened is said in minutes, hours and days.
pub mod time {
    /// Milliseconds in a minute.
    pub const MINUTE_MILLIS: i64 = 60_000;
    /// Minutes in an hour.
    pub const HOUR_MINUTES: i64 = 60;
    /// Hours in a day.
    pub const DAY_HOURS: i64 = 24;
    /// Hours a 12-hour clock counts; noon and midnight are shown as 12.
    pub const HALF_DAY_HOURS: u8 = 12;
    /// How long the system's readings of its time zone and clock are used before they are read
    /// again, in milliseconds: a change of either shows within a minute, and the system is not
    /// asked on every frame.
    pub const READINGS_KEPT_MILLIS: i64 = 60_000;
    /// How many instants' offsets are kept between readings: more than any screen shows at once.
    pub const READINGS_KEPT_INSTANTS: usize = 64;
}
