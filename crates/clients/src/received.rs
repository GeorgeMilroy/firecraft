//! Text that came from outside FireCraft: a project's display name and ID as Google lists them,
//! a service, permission or link named in an error answer.
//!
//! It is returned as it came, because an identifier must be checked and used as received. The
//! type says that it has not been cleaned yet: [`ReceivedText::cleaned`] gives the form that may
//! be shown (SEC-128: control and format characters made visible, cut at 200 characters). It has no `Display`, so that it
//! cannot be formatted into a message by accident, and its `Debug` form shows its length only,
//! because it may name a project or an account (SEC-041).

use std::fmt;

use firecraft_model::OutsideText;

/// Text from an answer, as received.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ReceivedText(String);

impl ReceivedText {
    /// Marks `text` as having come from outside.
    #[must_use]
    pub const fn new(text: String) -> Self {
        Self(text)
    }

    /// The text exactly as it was received: to be cleaned before it is shown (SEC-128).
    #[must_use]
    pub fn as_received(&self) -> &str {
        &self.0
    }

    /// The text, handed on.
    #[must_use]
    pub fn into_received(self) -> String {
        self.0
    }

    /// The text made safe to show: control and format characters made visible, and what is shown
    /// cut at 200 characters (SEC-128).
    #[must_use]
    pub fn cleaned(&self) -> OutsideText {
        OutsideText::clean(&self.0)
    }
}

/// Shows the length only: the text may name a project, an account or a resource (SEC-041).
impl fmt::Debug for ReceivedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ReceivedText(<{} bytes>)", self.0.len())
    }
}

#[cfg(test)]
mod tests {
    use super::ReceivedText;
    use firecraft_testkit::covers;

    #[test]
    fn text_from_outside_is_kept_whole_and_never_shown_by_debug() {
        covers!("SEC-128", "SEC-041");
        let text = "demo-project\u{202e}\n".repeat(30);
        let kept = ReceivedText::new(text.clone());
        assert_eq!(kept.as_received(), text, "kept as it came, not cut");
        let shown = format!("{kept:?}");
        assert!(!shown.contains("demo-project"), "{shown}");
        assert_eq!(shown, format!("ReceivedText(<{} bytes>)", text.len()));
        let cleaned = kept.cleaned();
        assert!(cleaned.was_cut());
        assert!(!cleaned.details().contains('\u{202e}') && !cleaned.details().contains('\n'));
    }
}
