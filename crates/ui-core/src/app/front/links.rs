//! Opening a web address that was found in the user's data or in the words of a server (SEC-032):
//! never by itself, and only after a question that shows the whole address, the very one that is
//! opened then.

use std::sync::Arc;

use firecraft_model::Error;
use firecraft_ports::Url;

use super::Front;
use crate::app::data::{Mailbox, failure};
use crate::app::view::ErrorReport;
use crate::data_views::value::{inert, link};
use crate::wire;

/// An address that the user is asked about.
#[derive(Clone, PartialEq, Eq)]
pub struct Asked {
    /// Another one for every question, so that an answer is always to what was read.
    pub number: u64,
    url: Url,
    written: String,
}

impl Asked {
    /// The address that is opened, whole. What cannot be seen in it stands as a mark.
    #[must_use]
    pub fn address(&self) -> String {
        inert(self.url.as_str()).0
    }

    /// The address as it was found, where that is written another way than the one that is
    /// opened: a name of a host in letters that look like others is opened in its plain form.
    #[must_use]
    pub fn written(&self) -> Option<String> {
        let found = inert(&self.written).0;
        let same = found == self.address() || format!("{found}/") == self.address();
        (!same).then_some(found)
    }

    /// The host it leads to, which an address can hide behind a name before an `@`.
    #[must_use]
    pub fn host(&self) -> String {
        inert(self.url.host_str().unwrap_or_default()).0
    }
}

/// The address is the user's data (SEC-091).
impl std::fmt::Debug for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(std::any::type_name::<Self>())
            .field(&self.number)
            .finish()
    }
}

/// See the module documentation.
#[derive(Default)]
pub struct Links {
    asked: Option<Asked>,
    last: u64,
    opening: Option<Mailbox<Result<(), Error>>>,
    /// The address was not opened.
    pub problem: Option<ErrorReport>,
}

impl std::fmt::Debug for Links {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("links"))
            .field(wire!("asked"), &self.asked)
            .field(wire!("opening"), &self.opening.is_some())
            .finish_non_exhaustive()
    }
}

impl Links {
    /// The address that the user is asked about.
    #[must_use]
    pub const fn asked(&self) -> Option<&Asked> {
        self.asked.as_ref()
    }

    /// Asks whether to open `text`, if it is a web address and nothing else.
    fn ask(&mut self, text: &str) {
        let Some(url) = link(text).and_then(|text| Url::parse(text).ok()) else {
            return;
        };
        if ![wire!("http"), wire!("https")].contains(&url.scheme()) || url.host_str().is_none() {
            return;
        }
        self.last = self.last.wrapping_add(1);
        self.problem = None;
        self.asked = Some(Asked {
            number: self.last,
            url,
            written: text.to_owned(),
        });
    }

    /// The user does not want it opened.
    pub fn leave(&mut self) {
        self.asked = None;
    }

    pub(super) fn follow(&mut self) {
        if let Some(result) = self.opening.as_ref().and_then(Mailbox::take) {
            self.opening = None;
            self.problem = result.err().map(|error| failure(&error));
        }
    }
}

/// The first web address in the words of a server, to be asked about: what stands around it ends
/// it, and so does the sign that ends a sentence.
#[must_use]
pub fn link_in(said: &str) -> Option<&str> {
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')');
    said.split(ends)
        .map(|word| word.trim_end_matches(['.', ',', ';', ':', '!', '?']))
        .find_map(link)
}

impl Front {
    pub(super) fn ask_link(&mut self, text: &str) {
        self.links.ask(text);
    }

    /// Opens the address of the question `number` in the browser of the system.
    pub fn open_link(&mut self, number: u64) {
        let Some(asked) = self.links.asked.take_if(|asked| asked.number == number) else {
            return;
        };
        let Some(opener) = self.opener.clone() else {
            return;
        };
        let mailbox = Mailbox::new();
        let (answer, wake) = (mailbox.clone(), Arc::clone(&self.wake));
        let task = self.spawner.spawn(Box::pin(async move {
            answer.put(opener.open_url(&asked.url).await);
            wake.notify();
        }));
        match task {
            Ok(()) => self.links.opening = Some(mailbox),
            Err(error) => self.links.problem = Some(failure(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Links, link_in};

    fn asked(text: &str) -> Option<super::Asked> {
        let mut links = Links::default();
        links.ask(text);
        links.asked
    }

    #[test]
    fn only_a_whole_web_address_is_asked_about() {
        covers!("SEC-032");
        for text in [
            "javascript:alert(1)",
            "file:///C:/Windows/system.ini",
            "ftp://example.com/",
            "mailto:ada@example.com",
            "https://",
            "https:///",
            "see https://example.com/",
            "https://example.com/ ",
            "https://example.com/\u{202e}gpj.exe",
            "https://exam\u{200b}ple.com/",
            "https://example.com/\nhttps://example.net/",
            "//example.com/",
            "",
        ] {
            assert!(asked(text).is_none(), "{text:?}");
        }
        for text in ["https://example.com/a?b=c#d", "HTTP://EXAMPLE.com"] {
            assert!(asked(text).is_some(), "{text}");
        }
    }

    #[test]
    fn the_address_that_is_shown_is_the_one_that_is_opened() {
        covers!("SEC-032");
        let plain = asked("https://example.com/a?b=c").unwrap();
        assert_eq!(plain.address(), plain.url.as_str());
        assert_eq!(plain.written(), None);
        assert_eq!(asked("https://example.com").unwrap().written(), None);
        // Cyrillic letters that look like Latin ones, and a name before the host.
        let other = asked("https://\u{430}\u{440}\u{440}le.example/").unwrap();
        assert!(other.address().starts_with("https://xn--"));
        assert!(other.written().is_some());
        let hidden = asked("https://example.com@example.net/login").unwrap();
        assert_eq!(hidden.host(), "example.net");
        assert!(hidden.address().contains("example.com@example.net"));
    }

    #[test]
    fn each_question_has_its_own_number_and_prints_no_address() {
        covers!("SEC-032", "SEC-091");
        let mut links = Links::default();
        links.ask("https://example.com/one");
        let first = links.asked().unwrap().number;
        links.ask("https://example.com/two");
        assert_ne!(links.asked().unwrap().number, first);
        assert!(!format!("{links:?}").contains("example"));
        links.leave();
        assert!(links.asked().is_none());
    }

    #[test]
    fn a_link_is_found_in_what_a_server_says() {
        covers!("SEC-032", "FS-051");
        let said = "The query requires an index. You can create it here: \
                    https://console.firebase.google.com/v1/r/project/demo-project/x?c=Ab_1.";
        assert_eq!(
            link_in(said),
            Some("https://console.firebase.google.com/v1/r/project/demo-project/x?c=Ab_1")
        );
        assert_eq!(
            link_in("(see <http://example.com/a>)"),
            Some("http://example.com/a")
        );
        assert_eq!(link_in("javascript:alert(1) and nothing"), None);
    }
}
