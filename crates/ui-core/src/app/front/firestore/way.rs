//! The words of undoing a change and of making it again, which is undoing its undo. Everything
//! that is said about either, in a question, on a button or in a notice, is said here, so that no
//! place speaks of the one where the other is done (UX-162).

use firecraft_i18n::tr;

use super::versions::Fixed;

/// Whether a change is taken back or made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Undo,
    Redo,
}

impl Way {
    // ----- buttons ------------------------------------------------------------------------------

    /// In the notice of the change.
    #[must_use]
    pub fn offer(self) -> String {
        match self {
            Self::Undo => tr!("Undo"),
            Self::Redo => tr!("Redo"),
        }
    }

    /// Under the question.
    #[must_use]
    pub fn button(self) -> String {
        match self {
            Self::Undo => tr!("Undo the change"),
            Self::Redo => tr!("Make it again"),
        }
    }

    /// Though others changed the documents since.
    #[must_use]
    pub fn anyway(self) -> String {
        match self {
            Self::Undo => tr!("Undo it all the same"),
            Self::Redo => tr!("Make it again all the same"),
        }
    }

    /// In place of a later change that cannot be undone.
    #[must_use]
    pub fn earlier(self) -> String {
        match self {
            Self::Undo => tr!("Undo the earlier change"),
            Self::Redo => tr!("Make the earlier change again"),
        }
    }

    /// Decides about one document of several.
    #[must_use]
    pub fn put(self, document: &str) -> String {
        match self {
            Self::Undo => tr!("Put {document} back all the same", document = document),
            Self::Redo => tr!(
                "Make the change of {document} again all the same",
                document = document
            ),
        }
    }

    #[must_use]
    pub fn put_shown(self) -> String {
        match self {
            Self::Undo => tr!("Put back all that are shown"),
            Self::Redo => tr!("Make it again for all that are shown"),
        }
    }

    // ----- questions ----------------------------------------------------------------------------

    #[must_use]
    pub fn question(self, count: usize) -> String {
        match self {
            Self::Undo => tr!(
                one: "Undo the change of {count} document?",
                other: "Undo the change of {count} documents?",
                count = count
            ),
            Self::Redo => tr!(
                one: "Make the change of {count} document again?",
                other: "Make the change of {count} documents again?",
                count = count
            ),
        }
    }

    /// What it does.
    #[must_use]
    pub fn does(self) -> String {
        match self {
            Self::Undo => tr!("What the change wrote is put back to what was there before it."),
            Self::Redo => tr!("What the undo put back is as the change had made it again."),
        }
    }

    /// That it can be taken back itself.
    #[must_use]
    pub fn afterwards(self) -> String {
        match self {
            Self::Undo => tr!("You can make the change again afterwards."),
            Self::Redo => tr!("You can undo it afterwards."),
        }
    }

    // ----- what became of it --------------------------------------------------------------------

    #[must_use]
    pub fn done(self) -> String {
        match self {
            Self::Undo => tr!("The change was undone."),
            Self::Redo => tr!("The change was made again."),
        }
    }

    #[must_use]
    pub fn not_done(self) -> String {
        match self {
            Self::Undo => tr!("Nothing was undone."),
            Self::Redo => tr!("The change was not made again."),
        }
    }

    /// The change is not what it was when this was offered.
    #[must_use]
    pub fn another(self) -> String {
        match self {
            Self::Undo => tr!(
                "The change is not what it was when undoing it was offered. Look at what is \
                 offered now."
            ),
            Self::Redo => tr!(
                "The change is not what it was when making it again was offered. Look at what is \
                 offered now."
            ),
        }
    }

    /// The title once the last change can be undone after all.
    #[must_use]
    pub fn can_now(self) -> String {
        match self {
            Self::Undo => tr!("The last change can be undone now"),
            Self::Redo => tr!("The last change can be made again now"),
        }
    }

    /// There was nothing left to do.
    #[must_use]
    pub fn was_done(self) -> String {
        match self {
            Self::Undo => {
                tr!(
                    "Nothing had to be undone: what the change wrote is as it was before it \
                     already."
                )
            }
            Self::Redo => {
                tr!(
                    "Nothing had to be made again: what the undo put back is as the change had \
                     made it already."
                )
            }
        }
    }

    #[must_use]
    pub fn not_known(self) -> String {
        match self {
            Self::Undo => {
                tr!("It is not known whether the change was undone: no answer came.")
            }
            Self::Redo => {
                tr!("It is not known whether the change was made again: no answer came.")
            }
        }
    }

    /// The documents were read after there was no answer.
    #[must_use]
    pub fn looked_up(self) -> String {
        match self {
            Self::Undo => tr!(
                "The documents were read: they are shown as they are now. If that is not what \
                 you wanted, choose the undo again. It changes nothing that was put back already."
            ),
            Self::Redo => tr!(
                "The documents were read: they are shown as they are now. If that is not what \
                 you wanted, make the change again once more. It changes nothing that was made \
                 again already."
            ),
        }
    }

    /// What it needs is not there any more.
    #[must_use]
    pub fn not_kept(self) -> String {
        match self {
            Self::Undo => {
                tr!("Its earlier versions are not kept any more, or it was undone already.")
            }
            Self::Redo => tr!(
                "What the change wrote is not kept any more, or the change was made again already."
            ),
        }
    }

    /// That it can never be done, for `reason`, which goes on in the sentence.
    #[must_use]
    pub fn cannot(self, reason: &str) -> String {
        match self {
            Self::Undo => tr!("It cannot be undone: {reason}.", reason = reason),
            Self::Redo => tr!("It cannot be made again: {reason}.", reason = reason),
        }
    }

    // ----- others changed the documents ---------------------------------------------------------

    /// What the version that it would bring back is called, and the one there is.
    #[must_use]
    pub fn versions(self) -> [String; 2] {
        let before = match self {
            Self::Undo => tr!("Before the change"),
            Self::Redo => tr!("As the change made it"),
        };
        [before, tr!("Now")]
    }

    /// The title of both versions of the document at `path`.
    #[must_use]
    pub fn compares(self, path: &str) -> String {
        match self {
            Self::Undo => tr!("{path}: before the change, and now", path = path),
            Self::Redo => tr!("{path}: as the change made it, and now", path = path),
        }
    }

    /// The same of a document that nothing can be done about.
    #[must_use]
    pub fn compares_fixed(self, path: &str) -> String {
        match self {
            Self::Undo => tr!("{path}: it cannot be put back", path = path),
            Self::Redo => tr!("{path}: it cannot be changed again", path = path),
        }
    }

    /// `count` documents are other ones now.
    #[must_use]
    pub fn differs(self, count: usize) -> String {
        match self {
            Self::Undo => tr!(
                one: "Nothing was undone: {count} document is not as the change left it. Undoing \
                      it all the same puts back what the change wrote, and loses what others \
                      wrote there since.",
                other: "Nothing was undone: {count} documents are not as the change left them. \
                        Undoing it all the same puts back what the change wrote, and loses what \
                        others wrote there since.",
                count = count
            ),
            Self::Redo => tr!(
                one: "The change was not made again: {count} document is not as the undo left \
                      it. Making it again all the same writes what the change wrote, and loses \
                      what others wrote there since.",
                other: "The change was not made again: {count} documents are not as the undo left \
                        them. Making it again all the same writes what the change wrote, and \
                        loses what others wrote there since.",
                count = count
            ),
        }
    }

    /// While `count` documents are not decided.
    #[must_use]
    pub fn waits(self, count: usize) -> String {
        match self {
            Self::Undo => tr!(
                one: "{count} document is not decided. FireCraft undoes a change whole or not at \
                      all: while one is left as it is, nothing is undone.",
                other: "{count} documents are not decided. FireCraft undoes a change whole or not \
                        at all: while one is left as it is, nothing is undone.",
                count = count
            ),
            Self::Redo => tr!(
                one: "{count} document is not decided. FireCraft makes a change again whole or \
                      not at all: while one is left as it is, nothing is changed.",
                other: "{count} documents are not decided. FireCraft makes a change again whole \
                        or not at all: while one is left as it is, nothing is changed.",
                count = count
            ),
        }
    }

    /// `count` documents were decided about before, and are not asked about again.
    #[must_use]
    pub fn decided(self, count: usize) -> String {
        match self {
            Self::Undo => tr!(
                one: "You decided about {count} other document already. It is put back with \
                      this, unless it changes again.",
                other: "You decided about {count} other documents already. They are put back with \
                        this, unless they change again.",
                count = count
            ),
            Self::Redo => tr!(
                one: "You decided about {count} other document already. It is changed again with \
                      this, unless others change it first.",
                other: "You decided about {count} other documents already. They are changed again \
                        with this, unless others change them first.",
                count = count
            ),
        }
    }

    /// The title when no answer came, and the documents do not tell whether it was done.
    #[must_use]
    pub fn unsure(self) -> String {
        match self {
            Self::Undo => tr!("It is not known whether the change was undone"),
            Self::Redo => tr!("It is not known whether the change was made again"),
        }
    }

    /// `count` documents are other ones after no answer came.
    #[must_use]
    pub fn differs_unsure(self, count: usize) -> String {
        match self {
            Self::Undo => tr!(
                one: "No answer came, and {count} document is neither as the change left it nor as \
                      it was before. Undoing it all the same puts back what the change wrote, and \
                      loses what others wrote there since.",
                other: "No answer came, and {count} documents are neither as the change left them \
                        nor as they were before. Undoing it all the same puts back what the \
                        change wrote, and loses what others wrote there since.",
                count = count
            ),
            Self::Redo => tr!(
                one: "No answer came, and {count} document is neither as the undo left it nor as \
                      the change had made it. Making it again all the same writes what the change \
                      wrote, and loses what others wrote there since.",
                other: "No answer came, and {count} documents are neither as the undo left them \
                        nor as the change had made them. Making it again all the same writes what \
                        the change wrote, and loses what others wrote there since.",
                count = count
            ),
        }
    }

    /// The title and the text when it only has to be tried again.
    #[must_use]
    pub fn raced(self) -> (String, String) {
        match self {
            Self::Undo => (
                tr!("Nothing was undone yet"),
                tr!(
                    "Something came between while it was being undone, but in every document what \
                     the change wrote is as it left it, or as it was before. You can try again."
                ),
            ),
            Self::Redo => (
                tr!("The change was not made again yet"),
                tr!(
                    "Something came between while it was being made again, but in every document \
                     what the undo put back is as it left it, or as the change had made it. You \
                     can try again."
                ),
            ),
        }
    }

    /// The title and the text when it cannot be done, whatever the user decides. With `unsure` no
    /// answer came, so that some of it may have been done.
    #[must_use]
    pub fn fixed(self, why: Option<Fixed>, unsure: bool) -> (String, String) {
        let so_far = if unsure {
            format!("{}.", self.unsure())
        } else {
            self.not_done()
        };
        match self {
            Self::Undo => {
                let why = match why {
                    Some(Fixed::NoMap) => tr!(
                        "A field that the change wrote was inside a map, and others have put \
                         another value in the place of that map. Undoing would remove what they \
                         wrote."
                    ),
                    Some(Fixed::FieldsUnknown) => tr!(
                        "It is not known which fields the change wrote, so that they cannot be \
                         told from what others wrote since."
                    ),
                    _ => tr!("One of the documents cannot be put back."),
                };
                (
                    tr!("This change cannot be undone as things are"),
                    tr!(
                        "{so_far} {reason} Edit the document by hand if you want the old value \
                         back.",
                        so_far = so_far,
                        reason = why
                    ),
                )
            }
            Self::Redo => {
                let why = match why {
                    Some(Fixed::NoMap) => tr!(
                        "A field that the change wrote is inside a map, and others have put \
                         another value in the place of that map. Making the change again would \
                         remove what they wrote."
                    ),
                    Some(Fixed::FieldsUnknown) => tr!(
                        "It is not known which fields the undo put back, so that they cannot be \
                         told from what others wrote since."
                    ),
                    _ => tr!("One of the documents cannot be changed again."),
                };
                (
                    tr!("This change cannot be made again as things are"),
                    tr!(
                        "{so_far} {reason} Edit the document by hand if you want what the change \
                         wrote.",
                        so_far = so_far,
                        reason = why
                    ),
                )
            }
        }
    }
}
