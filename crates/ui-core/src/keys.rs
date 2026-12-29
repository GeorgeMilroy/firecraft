//! Keys and their combinations as plain values, which each interface toolkit turns into its own.

/// A key a shortcut uses, by what it types on the layout in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    A,
    B,
    C,
    F,
    I,
    K,
    M,
    N,
    P,
    R,
    S,
    T,
    V,
    W,
    Comma,
    Tab,
    Enter,
    Escape,
    Delete,
    Space,
    Backslash,
    CloseBracket,
    OpenBracket,
    ArrowLeft,
    ArrowRight,
    Plus,
    Equals,
    Minus,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    F1,
    F2,
    F3,
    F6,
    F10,
}

/// The modifiers held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    /// Alt, or Option on macOS.
    pub alt: bool,
    /// Ctrl on every system, the Control key on macOS.
    pub ctrl: bool,
    /// Shift.
    pub shift: bool,
    /// `Mod`: Command on macOS and Ctrl elsewhere, on the web as well.
    pub command: bool,
}

impl Modifiers {
    /// No modifier.
    pub const NONE: Self = Self {
        alt: false,
        ctrl: false,
        shift: false,
        command: false,
    };
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    pub const COMMAND: Self = Self {
        command: true,
        ..Self::NONE
    };

    /// These modifiers and `other`'s.
    #[must_use]
    pub const fn plus(self, other: Self) -> Self {
        Self {
            alt: self.alt || other.alt,
            ctrl: self.ctrl || other.ctrl,
            shift: self.shift || other.shift,
            command: self.command || other.command,
        }
    }
}

/// A key pressed with modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shortcut {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl Shortcut {
    #[must_use]
    pub const fn new(modifiers: Modifiers, key: Key) -> Self {
        Self { modifiers, key }
    }
}
