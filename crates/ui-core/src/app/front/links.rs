//! Opening a web address that was found in the user's data or in the words of a server (SEC-032):
//! never by itself, and only after a question that shows the whole address, the very one that is
//! opened then.

use std::sync::Arc;

use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::outside::ELLIPSIS;
use firecraft_ports::Url;

use super::Front;
use crate::app::data::{Mailbox, failure};
use crate::app::view::{ErrorReport, said};
use crate::data_views::value::{inert, is_long_link, link, long_link_words};
use crate::wire;

/// An address that the user is asked about, with its texts for the question.
#[derive(Clone, PartialEq, Eq)]
pub struct Asked {
    /// Another one for every question, so that an answer is always to what was read.
    pub number: u64,
    url: Url,
    /// The address that is opened, whole. What cannot be seen in it stands as a mark.
    pub address: String,
    /// The address as it was found, where that is written another way than the one that is
    /// opened: a name of a host in letters that look like others is opened in its plain form.
    pub written: Option<String>,
    /// The host it leads to, which an address can hide behind a name before an `@`.
    pub host: String,
}

impl Asked {
    fn new(number: u64, url: Url, found: &str) -> Self {
        let address = inert(url.as_str()).0;
        let found = inert(found).0;
        let same = found == address || address.strip_suffix('/') == Some(&found);
        Self {
            number,
            address,
            written: (!same).then_some(found),
            host: inert(url.host_str().unwrap_or_default()).0,
            url,
        }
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
        if is_long_link(text) {
            self.problem = Some(said(long_link_words()));
            return;
        }
        let Some(url) = link(text).and_then(|text| Url::parse(text).ok()) else {
            return;
        };
        if ![wire!("http"), wire!("https")].contains(&url.scheme()) || url.host_str().is_none() {
            return;
        }
        // What is opened is longer than what was found where its letters have to be encoded.
        if is_long_link(url.as_str()) {
            self.problem = Some(said(long_link_words()));
            return;
        }
        self.last = self.last.wrapping_add(1);
        self.problem = None;
        self.asked = Some(Asked::new(self.last, url, text));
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
/// it, and so does the sign that ends a sentence. One that was cut leads elsewhere, so it is none.
/// One that is too long to be opened is the reason why it is not.
#[must_use]
pub fn link_in(said: &str) -> Option<Result<&str, String>> {
    let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')');
    said.split(ends)
        .filter(|word| !word.contains(ELLIPSIS))
        .map(|word| word.trim_end_matches(['.', ',', ';', ':', '!', '?']))
        .find_map(|word| match link(word) {
            Some(address) => Some(Ok(address)),
            None => is_long_link(word).then(|| Err(long_link_words())),
        })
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
            self.links.problem = Some(said(tr!(
                "The address was not opened: no browser can be started from here."
            )));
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

    use super::{Links, link_in, long_link_words};
    use crate::tokens::data::LINK_CHARACTERS;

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
            // A mark that stands for what cannot be shown.
            "https://example.com/\u{25a1}",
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
        assert_eq!(plain.address, plain.url.as_str());
        assert_eq!(plain.written, None);
        assert_eq!(asked("https://example.com").unwrap().written, None);
        // Cyrillic letters that look like Latin ones, and a name before the host.
        let other = asked("https://\u{430}\u{440}\u{440}le.example/").unwrap();
        assert!(other.address.starts_with("https://xn--"));
        assert!(other.written.is_some());
        let hidden = asked("https://example.com@example.net/login").unwrap();
        assert_eq!(hidden.host, "example.net");
        assert!(hidden.address.contains("example.com@example.net"));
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
            Some(Ok(
                "https://console.firebase.google.com/v1/r/project/demo-project/x?c=Ab_1"
            ))
        );
        assert_eq!(
            link_in("(see <http://example.com/a>)"),
            Some(Ok("http://example.com/a"))
        );
        assert_eq!(link_in("javascript:alert(1) and nothing"), None);
        // What was cut, and what holds a mark, leads elsewhere.
        for said in [
            "at https://example.com/v1/r/pro\u{2026}",
            "at https://example.com/v1/\u{2026}.",
            "at https://example.com/\u{25a1}/a",
        ] {
            assert_eq!(link_in(said), None, "{said}");
        }
        // One that nobody reads to its end is there, and is not opened.
        let long = "a".repeat(LINK_CHARACTERS);
        let of = |end: &str| format!("Create it here: https://example.com/{long}{end}");
        assert_eq!(link_in(&of(".")), Some(Err(long_link_words())));
        assert_eq!(link_in(&of("\u{2026}")), None);
    }

    #[test]
    fn an_address_that_nobody_reads_to_its_end_is_refused_with_the_reason() {
        covers!("SEC-032");
        let of = |length: usize| {
            let begins = "https://example.com/";
            format!(
                "{begins}{}",
                "a".repeat(length.saturating_sub(begins.len()))
            )
        };
        let mut links = Links::default();
        links.ask(&of(LINK_CHARACTERS));
        assert!(links.asked().is_some() && links.problem.is_none());
        links.leave();
        links.ask(&of(LINK_CHARACTERS + 1));
        assert!(links.asked().is_none());
        let why = links.problem.unwrap().message;
        assert!(
            why == long_link_words() && !why.contains("example"),
            "{why}"
        );
        // What is no web address is none at any length.
        let long = "a".repeat(LINK_CHARACTERS);
        for text in [
            format!("javascript:{long}"),
            format!("https://example.com/ is where it stands: {long}"),
            format!("https://example.com/{long}\u{202e}"),
            format!("https:///{long}"),
        ] {
            let mut links = Links::default();
            links.ask(&text);
            assert!(links.asked().is_none() && links.problem.is_none());
        }
    }

    #[test]
    fn an_address_that_grows_too_long_as_it_is_opened_is_refused_too() {
        covers!("SEC-032");
        let of = |count: usize| format!("https://example.com/{}", "\u{3042}".repeat(count));
        let mut links = Links::default();
        links.ask(&of(400));
        assert!(links.asked().is_some() && links.problem.is_none());
        links.leave();
        let text = of(4_000);
        assert!(text.chars().count() < LINK_CHARACTERS);
        links.ask(&text);
        assert!(links.asked().is_none());
        assert_eq!(links.problem.unwrap().message, long_link_words());
    }
}
