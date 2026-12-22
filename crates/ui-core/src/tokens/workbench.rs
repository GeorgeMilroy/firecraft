//! The sizes of the compact workbench that `firecraft-gui` draws, in points. They take the place
//! of the sizes of the same name in [`super`], which `firecraft-ui` still draws with, and go
//! there once that crate is gone.
//!
//! A control is never smaller than a pointer target ([`super::target`]), whatever these say.

/// The type scale.
pub mod text {
    pub const DISPLAY: f32 = 22.0;
    pub const TITLE: f32 = 16.0;
    pub const HEADING: f32 = 14.0;
    pub const BODY: f32 = 13.0;
    pub const BUTTON: f32 = 13.0;
    pub const SMALL: f32 = 13.0;
    pub const CAPTION: f32 = 12.0;
    /// The label over a section, in capitals.
    pub const LABEL: f32 = 11.0;
    pub const MONO: f32 = 13.0;
    pub const MONO_SMALL: f32 = 12.0;
}

/// Corner radii.
pub mod radius {
    /// Rows and tags.
    pub const ROW: f32 = 4.0;
    pub const CONTROL: f32 = 6.0;
    /// Groups, menus and dialogs.
    pub const CARD: f32 = 8.0;
}

/// Control heights.
pub mod control {
    pub const COMPACT: f32 = 24.0;
    pub const REGULAR: f32 = 28.0;
    pub const LARGE: f32 = 32.0;
}

/// Row heights.
pub mod row {
    /// Of a table and a menu at the default density.
    pub const COMFORTABLE: f32 = 28.0;
    /// Of the sidebar's tree at the default density.
    pub const SIDE: f32 = 26.0;
    /// Of both at the compact density.
    pub const COMPACT: f32 = 24.0;
}

/// Icon sizes.
pub mod icon {
    pub const XS: f32 = 13.0;
    pub const S: f32 = 15.0;
    pub const M: f32 = 16.0;
    pub const L: f32 = 20.0;
}

/// The regions of the window.
pub mod shell {
    pub const TOP_BAR: f32 = 36.0;
    pub const STATUS_BAR: f32 = 28.0;
    /// How far each level of the sidebar's tree is indented.
    pub const INDENT: f32 = 14.0;
    /// The panel with the details of a row.
    pub const DETAILS: f32 = 320.0;
    /// The search field of a list's toolbar.
    pub const FILTER: f32 = 260.0;
    /// The dialog that adds a connection, whose steps are forms.
    pub const FORM: f32 = 600.0;
    /// The column of a form's labels.
    pub const LABEL: f32 = 152.0;
}

/// Home's list and the panel it starts with.
pub mod home {
    /// The columns of a project's row: its project ID, its last use and its environment. The
    /// name and the account share the rest.
    pub const COLUMNS: [f32; 3] = [216.0, 128.0, 112.0];
    /// The widest the panel for the first project grows.
    pub const START: f32 = 440.0;
    /// The brand's mark over it.
    pub const MARK: f32 = 56.0;
}

/// The query over the results of a collection's tab, and the editors of typed values.
pub mod query {
    /// The column with the names of the query's parts.
    pub const LABEL: f32 = 60.0;
    /// The list of a condition's operators.
    pub const OPERATOR: f32 = 176.0;
    /// The list of a value's types.
    pub const KIND: f32 = 116.0;
    /// The narrowest and the widest the field of a path grows.
    pub const PATH: [f32; 2] = [120.0, 220.0];
    /// The widest the editor of a value grows.
    pub const VALUE: f32 = 420.0;
    /// A field for a number of documents.
    pub const NUMBER: f32 = 104.0;
    /// The most of the tab's height that the builder takes: the results keep the rest.
    pub const SHARE: f32 = 0.45;
    /// The most that a refusal with its index takes over the documents that were there before.
    pub const REFUSAL: f32 = 0.28;
}

/// The command palette.
pub mod palette {
    pub const WIDTH: f32 = 620.0;
}

/// The share of an environment's color in the top bar, which it tints: Production, Staging,
/// Development and Local.
pub const BAR_TINT: [f32; 4] = [0.2, 0.09, 0.07, 0.07];
