//! What each line of written JSON shows, whichever line it is: the field or the element, by the
//! names on the way to it. So Find knows a line again when others come before it (UX-108).

use std::hash::Hash;

use super::json::{Outline, string_end};
use super::search::mark_of;

/// An object or an array that is open at a line.
struct Opened {
    mark: u64,
    /// How many of its elements came, by which those without a name are told apart.
    count: usize,
}

/// The marks of the lines of one text, as far as they were asked for. Every line is read once.
#[derive(Default)]
pub struct LineMarks {
    marks: Vec<u64>,
    open: Vec<Opened>,
}

impl LineMarks {
    /// What tells `line` of `text` from its others.
    pub fn of(&mut self, text: &str, outline: &Outline, line: usize) -> u64 {
        while self.marks.len() <= line && self.marks.len() < outline.len() {
            let mark = self.read(outline.line(text, self.marks.len()));
            self.marks.push(mark);
        }
        self.marks.get(line).copied().unwrap_or_default()
    }

    fn read(&mut self, line: &str) -> u64 {
        let line = line.trim();
        if line.starts_with(['}', ']']) {
            let opened = self.open.pop().map(|opened| opened.mark);
            return mark(opened, false, line.chars().next());
        }
        let name = line
            .starts_with('"')
            .then(|| line.split_at_checked(string_end(line.as_bytes(), 0)))
            .flatten()
            .filter(|(_, rest)| rest.starts_with(':'))
            .map(|(name, _)| name);
        let parent = self.open.last_mut().map(|opened| {
            opened.count = opened.count.saturating_add(1);
            (opened.mark, opened.count)
        });
        let within = parent.map(|(mark, _)| mark);
        let mark = match name {
            Some(name) => mark(within, true, name),
            None => mark(within, true, parent.map(|(_, count)| count)),
        };
        if line.ends_with(['{', '[']) {
            self.open.push(Opened { mark, count: 0 });
        }
        mark
    }
}

fn mark(within: Option<u64>, begins: bool, thing: impl Hash) -> u64 {
    mark_of(&(within, begins, thing))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use firecraft_testkit::covers;

    use super::LineMarks;
    use crate::data_views::json::Outline;

    fn marks(text: &str) -> Vec<(String, u64)> {
        let outline = Outline::of(text, false);
        let mut marks = LineMarks::default();
        // Asked for from the end, they are the same.
        marks.of(text, &outline, outline.len().saturating_sub(1));
        let line = |line| outline.line(text, line).trim().to_owned();
        (0..outline.len())
            .map(|at| (line(at), marks.of(text, &outline, at)))
            .collect()
    }

    #[test]
    fn a_line_is_known_by_its_document_and_field() {
        covers!(UI: "UX-108");
        let before = marks(
            r#"{
  "ada": {
    "name": "Ada",
    "tags": [
      "x",
      "x",
      {
        "name": "{"
      }
    ]
  },
  "berto": {
    "name": "Ada",
    "tags": []
  }
}"#,
        );
        let all: HashSet<u64> = before.iter().map(|(_, mark)| *mark).collect();
        assert_eq!(all.len(), before.len(), "no two lines are the same");
        let after = marks(
            r#"{
  "aaron": {
    "name": "Ada"
  },
  "berto": {
    "age": 7,
    "name": "Other"
  },
  "ada": {
    "tags": [
      "x",
      "y",
      {
        "name": "["
      }
    ]
  }
}"#,
        );
        // Line by line: where each is now, by what it shows.
        let now = |at: usize| after.iter().position(|(_, mark)| *mark == before[at].1);
        assert_eq!(now(1), Some(8), "ada");
        assert_eq!(now(2), None, "ada has no name any more");
        assert_eq!(now(5), Some(11), "the second element");
        assert_eq!(now(7), Some(13), "a field in the third");
        assert_eq!(now(10), Some(16), "the end of ada");
        assert_eq!(now(12), Some(6), "the name of berto");
    }
}
