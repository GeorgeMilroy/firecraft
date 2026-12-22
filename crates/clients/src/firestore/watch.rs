//! What a read of documents has received so far, for a caller that may drop the read before it
//! ends.
//!
//! A cancelled command is dropped where it waits (ARC-037), and the documents that had arrived by
//! then were read, and billed, all the same (FS-140). The caller makes a [`ReadWatch`], gives it
//! to the read, and asks it for the counts when the read did not end.

use std::sync::{Mutex, MutexGuard, PoisonError};

use firecraft_model::json::{self, Limits};

use super::listing::{Listing, count_entry};
use super::stream::MessageStream;
use super::{Counts, DOCUMENTS_ANSWER_LIMIT, MAX_JSON_DEPTH};

/// What a read received: the attempts that broke off, and the one under way.
#[derive(Default)]
struct Received {
    /// What the attempts that broke off received.
    before: Counts,
    /// What the attempt under way received, where its reader counts it as it arrives.
    now: Counts,
    /// The bytes of a listing's page, which is read once whole, and which listing it is of.
    page: Vec<u8>,
    listing: Option<Listing>,
}

impl Received {
    /// What the attempt under way received.
    fn attempt(&self) -> Counts {
        match self.listing {
            Some(listing) => self.now.plus(entries_arrived(&self.page, listing)),
            None => self.now,
        }
    }
}

/// Tells what a read has received, also after its future was dropped (FS-140).
#[derive(Default)]
pub struct ReadWatch(Mutex<Received>);

impl ReadWatch {
    /// A watch for one read.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// What every attempt of the read received so far: each document whose last byte arrived.
    #[must_use]
    pub fn counts(&self) -> Counts {
        let received = self.received();
        received.before.plus(received.attempt())
    }

    fn received(&self) -> MutexGuard<'_, Received> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The attempt under way received `counts` in all.
    pub(super) fn attempt_received(&self, counts: Counts) {
        self.received().now = counts;
    }

    /// The read is one of a page of `listing`.
    pub(super) fn reads_page_of(&self, listing: Listing) {
        self.received().listing = Some(listing);
    }

    /// The next bytes of the page.
    pub(super) fn page_bytes(&self, chunk: &[u8]) {
        self.received().page.extend_from_slice(chunk);
    }

    /// The attempt under way broke off and another follows: only what it received is kept.
    pub(super) fn attempt_broke_off(&self) {
        let mut received = self.received();
        received.before = received.before.plus(received.attempt());
        received.now = Counts::default();
        received.page.clear();
    }

    /// The page, whose last byte has arrived: its reader counts it from here, and
    /// [`ReadWatch::counts`] tells what the attempts before it received.
    pub(super) fn take_page(&self) -> Vec<u8> {
        std::mem::take(&mut self.received().page)
    }
}

/// How much was received, never what.
impl std::fmt::Debug for ReadWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("ReadWatch").field(&self.counts()).finish()
    }
}

/// What the entries of `page`, the beginning of a page of `listing` or all of it, count for the
/// meter: those whose last byte is there, as [`super::listing::read_page`] counts them.
pub(super) fn entries_arrived(page: &[u8], listing: Listing) -> Counts {
    let mut counts = Counts::default();
    let Some(entries) = documents_array(page) else {
        return counts;
    };
    let mut stream = MessageStream::new(Limits {
        max_bytes: DOCUMENTS_ANSWER_LIMIT,
        max_depth: MAX_JSON_DEPTH,
    });
    let mut each = |_: usize, entry: json::Value| -> Result<(), ()> {
        count_entry(&mut counts, &entry, listing);
        Ok(())
    };
    // The reading ends with the array, where the page goes on, or at the first entry that is not
    // JSON: what came before it is counted.
    let _ = stream.feed(entries, &mut each);
    counts
}

/// The bytes of `page` from the `[` of its member `documents`, when they have arrived.
fn documents_array(page: &[u8]) -> Option<&[u8]> {
    let mut depth = 0_usize;
    // Where the string being read starts, and the last string of the outermost object.
    let mut string: Option<usize> = None;
    let mut escaped = false;
    let mut last: &[u8] = &[];
    let mut named = false;
    for (at, &byte) in page.iter().enumerate() {
        if let Some(start) = string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                string = None;
                last = page.get(start..at).unwrap_or_default();
            }
            continue;
        }
        match byte {
            b'"' => string = Some(at.saturating_add(1)),
            b':' if depth == 1 => named = last == b"documents",
            b'[' if depth == 1 && named => return page.get(at..),
            b'{' | b'[' => depth = depth.saturating_add(1),
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 1 => named = false,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Counts, Listing, entries_arrived};

    /// Every prefix of a page counts exactly the entries whose closing brace is in it, whatever
    /// the strings and the other members hold; the whole page counts as its reader does.
    #[test]
    fn a_page_cut_anywhere_counts_the_entries_that_are_whole() {
        covers!("FS-140", "FS-142");
        let entries = [
            r#"{"name":"a/b","fields":{"documents":{"stringValue":"]}\"[{"}},"createTime":"t"}"#,
            r#"{"name":"a/c"}"#,
            r#"{"name":"a/d","updateTime":"t"}"#,
        ];
        let head = r#"{"nextPageToken":"documents","other":{"documents":[{},{}]}, "documents" : ["#;
        let page = format!("{head}{}],\"more\":[{{}}]}}", entries.join(","));
        let mut ends = Vec::new();
        let mut at = head.len();
        for entry in entries {
            at = at.checked_add(entry.len()).unwrap();
            ends.push(at);
            at = at.checked_add(1).unwrap();
        }
        for cut in 0..=page.len() {
            let whole = ends.iter().filter(|end| **end <= cut).count();
            let part = page.as_bytes().get(..cut).unwrap();
            let all = Counts {
                reads: u64::try_from(whole).unwrap(),
                ..Counts::default()
            };
            assert_eq!(entries_arrived(part, Listing::Documents), all, "{cut}");
            let missing = u64::from(whole >= 2);
            let apart = Counts {
                reads: all.reads.saturating_sub(missing),
                estimated_reads: missing,
                ..Counts::default()
            };
            assert_eq!(entries_arrived(part, Listing::WithMissing), apart, "{cut}");
        }
        for not_a_page in ["", "[", r#"{"documents":{"#, r#"["documents",[{}]]"#] {
            assert_eq!(
                entries_arrived(not_a_page.as_bytes(), Listing::Documents),
                Counts::default(),
                "{not_a_page}"
            );
        }
    }
}
