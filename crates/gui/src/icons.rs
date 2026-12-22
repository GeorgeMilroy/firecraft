//! Icons from Lucide (ISC), drawn as glyphs of the embedded Lucide font (UX-065).
//!
//! The code points are those of the `lucide-static` 1.94.0 package, the release of
//! `assets/fonts/Lucide.ttf`; adding an icon means adding its name and code point here.
//!
//! An icon never carries meaning alone (UX-123): a component pairs it with text or gives it an
//! accessible name. The glyph itself is not in the accessibility tree.

use gpui::{Div, Hsla, ParentElement as _, Pixels, SharedString, Styled as _, div};

use crate::text::ICONS;

/// An icon the interface uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    ArrowDown,
    ArrowUp,
    Bell,
    Braces,
    Check,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    CircleAlert,
    CircleCheck,
    CircleHelp,
    CloudOff,
    Code,
    Columns2,
    Copy,
    Database,
    Dot,
    Ellipsis,
    EllipsisVertical,
    Eraser,
    ExternalLink,
    Eye,
    EyeOff,
    File,
    FileText,
    Flame,
    FlaskConical,
    Folder,
    GripVertical,
    Hash,
    History,
    House,
    Inbox,
    Info,
    Laptop,
    ListTree,
    Lock,
    LockOpen,
    Menu,
    Minus,
    PanelRight,
    Pencil,
    Pin,
    Plus,
    RefreshCw,
    Rows2,
    Search,
    Settings,
    Star,
    Table,
    Trash,
    TriangleAlert,
    Undo,
    User,
    X,
}

impl Icon {
    /// Every icon, in alphabetical order.
    pub const ALL: &[Self] = &[
        Self::ArrowDown,
        Self::ArrowUp,
        Self::Bell,
        Self::Braces,
        Self::Check,
        Self::ChevronDown,
        Self::ChevronLeft,
        Self::ChevronRight,
        Self::ChevronUp,
        Self::CircleAlert,
        Self::CircleCheck,
        Self::CircleHelp,
        Self::CloudOff,
        Self::Code,
        Self::Columns2,
        Self::Copy,
        Self::Database,
        Self::Dot,
        Self::Ellipsis,
        Self::EllipsisVertical,
        Self::Eraser,
        Self::ExternalLink,
        Self::Eye,
        Self::EyeOff,
        Self::File,
        Self::FileText,
        Self::Flame,
        Self::FlaskConical,
        Self::Folder,
        Self::GripVertical,
        Self::Hash,
        Self::History,
        Self::House,
        Self::Inbox,
        Self::Info,
        Self::Laptop,
        Self::ListTree,
        Self::Lock,
        Self::LockOpen,
        Self::Menu,
        Self::Minus,
        Self::PanelRight,
        Self::Pencil,
        Self::Pin,
        Self::Plus,
        Self::RefreshCw,
        Self::Rows2,
        Self::Search,
        Self::Settings,
        Self::Star,
        Self::Table,
        Self::Trash,
        Self::TriangleAlert,
        Self::Undo,
        Self::User,
        Self::X,
    ];

    /// The icon's character in the Lucide font.
    #[must_use]
    pub const fn glyph(self) -> char {
        match self {
            Self::ArrowDown => '\u{e042}',
            Self::ArrowUp => '\u{e04a}',
            Self::Bell => '\u{e059}',
            Self::Braces => '\u{e36a}',
            Self::Check => '\u{e06c}',
            Self::ChevronDown => '\u{e06d}',
            Self::ChevronLeft => '\u{e06e}',
            Self::ChevronRight => '\u{e06f}',
            Self::ChevronUp => '\u{e070}',
            Self::CircleAlert => '\u{e077}',
            Self::CircleCheck => '\u{e226}',
            Self::CircleHelp => '\u{e082}',
            Self::CloudOff => '\u{e08d}',
            Self::Code => '\u{e093}',
            Self::Columns2 => '\u{e098}',
            Self::Copy => '\u{e09e}',
            Self::Database => '\u{e0ad}',
            Self::Dot => '\u{e44f}',
            Self::Ellipsis => '\u{e0b6}',
            Self::EllipsisVertical => '\u{e0b7}',
            Self::Eraser => '\u{e28f}',
            Self::ExternalLink => '\u{e0b9}',
            Self::Eye => '\u{e0ba}',
            Self::EyeOff => '\u{e0bb}',
            Self::File => '\u{e0c0}',
            Self::FileText => '\u{e0cc}',
            Self::Flame => '\u{e0d2}',
            Self::FlaskConical => '\u{e0d5}',
            Self::Folder => '\u{e0d7}',
            Self::GripVertical => '\u{e0eb}',
            Self::Hash => '\u{e0ef}',
            Self::History => '\u{e1f5}',
            Self::House => '\u{e0f5}',
            Self::Inbox => '\u{e0f7}',
            Self::Info => '\u{e0f9}',
            Self::Laptop => '\u{e1cd}',
            Self::ListTree => '\u{e408}',
            Self::Lock => '\u{e10b}',
            Self::LockOpen => '\u{e10c}',
            Self::Menu => '\u{e115}',
            Self::Minus => '\u{e11c}',
            Self::PanelRight => '\u{e431}',
            Self::Pencil => '\u{e1f9}',
            Self::Pin => '\u{e259}',
            Self::Plus => '\u{e13d}',
            Self::RefreshCw => '\u{e145}',
            Self::Rows2 => '\u{e439}',
            Self::Search => '\u{e151}',
            Self::Settings => '\u{e154}',
            Self::Star => '\u{e176}',
            Self::Table => '\u{e2f9}',
            Self::Trash => '\u{e18e}',
            Self::TriangleAlert => '\u{e193}',
            Self::Undo => '\u{e2a1}',
            Self::User => '\u{e19f}',
            Self::X => '\u{e1b2}',
        }
    }

    /// The icon drawn `size` points square, in `color`.
    #[must_use]
    pub fn draw(self, size: Pixels, color: impl Into<Hsla>) -> Div {
        div()
            .flex_none()
            .size(size)
            .font_family(ICONS)
            .text_size(size)
            .line_height(size)
            .text_color(color.into())
            .child(SharedString::from(String::from(self.glyph())))
    }
}
