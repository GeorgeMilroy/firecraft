//! The parts of Markdown the document checks read: fenced code, table rows, headings and their
//! anchors, relative links, and cited IDs.
//!
//! This is not a general Markdown parser. It follows the conventions the documents use, which
//! `cargo xtask specs` keeps them to, and the rules GitHub applies when it renders them.

use std::collections::{BTreeMap, BTreeSet};

/// One line of a document, numbered from 1.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    pub number: usize,
    pub text: &'a str,
    /// Inside a fenced code block, or a fence line itself.
    pub fenced: bool,
}

/// Splits a document into lines and marks which belong to fenced code blocks.
pub fn lines(text: &str) -> Vec<Line<'_>> {
    let mut fence: Option<&str> = None;
    let mut out = Vec::new();
    for (index, text) in text.lines().enumerate() {
        let number = index.saturating_add(1);
        let trimmed = text.trim_start();
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|marker| trimmed.starts_with(marker));
        match (fence, marker) {
            (None, Some(marker)) => {
                fence = Some(marker);
                out.push(Line {
                    number,
                    text,
                    fenced: true,
                });
            }
            (Some(open), Some(marker)) if open == marker => {
                fence = None;
                out.push(Line {
                    number,
                    text,
                    fenced: true,
                });
            }
            _ => out.push(Line {
                number,
                text,
                fenced: fence.is_some(),
            }),
        }
    }
    out
}

/// The line of a code fence that is opened and never closed, if there is one. Everything after
/// it would be read as code, so its links and definitions would go unchecked.
pub fn unclosed_fence(text: &str) -> Option<usize> {
    // The same reading as [`lines`].
    let mut fence: Option<(&str, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        let marker = ["```", "~~~"]
            .into_iter()
            .find(|marker| trimmed.starts_with(marker));
        match (fence, marker) {
            (None, Some(marker)) => fence = Some((marker, index.saturating_add(1))),
            (Some((open, _)), Some(marker)) if open == marker => fence = None,
            _ => {}
        }
    }
    fence.map(|(_, line)| line)
}

/// A link reference definition, `[label]: target`, as its normalized label and its target.
/// Footnotes (`[^1]: …`) are not links.
pub fn reference_definition(line: &str) -> Option<(String, &str)> {
    let indent = line
        .len()
        .saturating_sub(line.trim_start_matches(' ').len());
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start().strip_prefix('[')?;
    let (label, after) = rest.split_once("]:")?;
    if label.starts_with('^') || label.trim().is_empty() || label.contains('[') {
        return None;
    }
    let target = after.split_whitespace().next()?;
    let target = target
        .strip_prefix('<')
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(target);
    Some((normalize_label(label), target))
}

/// A reference label as Markdown compares it: case and runs of white space do not matter.
pub fn normalize_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The labels of the reference links in a line, `[text][label]` and `[label][]`, outside code
/// spans.
pub fn reference_uses(line: &str) -> Vec<String> {
    let mut labels = Vec::new();
    for (index, segment) in line.split('`').enumerate() {
        if index % 2 == 1 {
            continue;
        }
        let mut rest = segment;
        while let Some(open) = rest.find('[') {
            let after_open = rest.get(open.saturating_add(1)..).unwrap_or_default();
            let Some(close) = after_open.find(']') else {
                break;
            };
            let text = after_open.get(..close).unwrap_or_default();
            let after_text = after_open
                .get(close.saturating_add(1)..)
                .unwrap_or_default();
            if let Some(reference) = after_text.strip_prefix('[')
                && let Some(end) = reference.find(']')
                && !text.contains('[')
            {
                let label = reference.get(..end).unwrap_or_default();
                let label = if label.is_empty() { text } else { label };
                if !label.trim().is_empty() {
                    labels.push(normalize_label(label));
                }
                rest = reference.get(end.saturating_add(1)..).unwrap_or_default();
                continue;
            }
            rest = after_open;
        }
    }
    labels
}

/// The trimmed cells of a table row, or `None` when the line is not one. An escaped pipe (`\|`)
/// stays inside its cell, as GitHub renders it.
pub fn table_cells(line: &str) -> Option<Vec<String>> {
    let row = line.trim().strip_prefix('|')?;
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = row.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                current.push('|');
                chars.next();
            }
            '|' => {
                cells.push(current.trim().to_owned());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        cells.push(current.trim().to_owned());
    }
    Some(cells)
}

/// Whether the cells are a table's header separator, such as `| --- | :-: |`.
pub fn is_separator(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            !cell.is_empty() && cell.contains('-') && cell.chars().all(|c| c == '-' || c == ':')
        })
}

/// Why a run of table rows is not drawn as the table it is written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotATable {
    /// No header row with a separator line under it starts the run. GitHub shows such rows as
    /// text, or, where a line of text stands between them and a table above with no blank line,
    /// as rows of that table, the line of text included: a table ends only at a blank line or at
    /// another kind of block, so a line of text right after a row is a row too.
    NoHeader,
    /// The separator line has another number of cells than the header row, and GitHub then draws
    /// no table at all.
    Mismatched {
        /// The cells of the header row.
        header: usize,
        /// The cells of the separator line.
        separator: usize,
    },
}

/// The first line of every run of table rows that is not a table, and why. GitHub draws a table
/// only where a separator line with as many cells stands under a header row. Rows that are not
/// in the table they seem to be in are easy to write and hard to see in the source; a
/// requirement in such a row would still be read by these tools, and not as written by anyone
/// who reads the rendered page.
pub fn rows_outside_a_table(lines: &[Line<'_>]) -> Vec<(usize, NotATable)> {
    let is_row = |line: &Line<'_>| !line.fenced && table_cells(line.text).is_some();
    lines
        .chunk_by(|a, b| is_row(a) == is_row(b))
        .filter(|run| run.first().is_some_and(is_row))
        .filter_map(|run| {
            let first = run.first()?;
            let header = table_cells(first.text).unwrap_or_default();
            let separator = run
                .get(1)
                .and_then(|line| table_cells(line.text))
                .filter(|cells| is_separator(cells));
            match separator {
                None => Some((first.number, NotATable::NoHeader)),
                Some(cells) if cells.len() != header.len() => Some((
                    first.number,
                    NotATable::Mismatched {
                        header: header.len(),
                        separator: cells.len(),
                    },
                )),
                Some(_) => None,
            }
        })
        .collect()
}

/// Removes `**` and `*` emphasis around a whole cell, so that `**FS-001**` reads as `FS-001`.
pub fn unemphasize(cell: &str) -> &str {
    let mut cell = cell.trim();
    for marker in ["**", "*", "__", "_"] {
        if let Some(inner) = cell
            .strip_prefix(marker)
            .and_then(|rest| rest.strip_suffix(marker))
        {
            cell = inner.trim();
        }
    }
    cell
}

/// The anchor GitHub gives a heading: lower case, punctuation removed except hyphens and
/// underscores, each space turned into a hyphen. Link text counts; link targets do not.
pub fn slug(heading: &str) -> String {
    strip_link_targets(heading)
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| {
            if c == ' ' {
                Some('-')
            } else if c.is_alphanumeric() || c == '-' || c == '_' {
                Some(c)
            } else {
                None
            }
        })
        .collect()
}

/// Replaces each `[text](target)` with `text`.
fn strip_link_targets(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(link) = next_link(rest) {
        out.push_str(rest.get(..link.start).unwrap_or_default());
        out.push_str(link.text);
        rest = rest.get(link.end..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

/// The text of a heading line, or `None` when the line is not an ATX heading.
pub fn heading(line: &str) -> Option<&str> {
    let hashes = line.bytes().take_while(|byte| *byte == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = line.get(hashes..)?;
    if !rest.starts_with(' ') {
        return None;
    }
    Some(rest.trim().trim_end_matches('#').trim_end())
}

/// Every anchor a document defines, with the numbered suffixes GitHub adds to repeated headings.
pub fn anchors(text: &str) -> BTreeSet<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut anchors = BTreeSet::new();
    for line in lines(text) {
        if line.fenced {
            continue;
        }
        let Some(heading) = heading(line.text) else {
            continue;
        };
        let base = slug(heading);
        let count = seen.entry(base.clone()).or_insert(0);
        if *count == 0 {
            anchors.insert(base);
        } else {
            anchors.insert(format!("{base}-{count}"));
        }
        *count = count.saturating_add(1);
    }
    anchors
}

struct Link<'a> {
    start: usize,
    end: usize,
    text: &'a str,
    target: &'a str,
}

/// The length of a link title with the white space before it and the `)` after it, such as
/// ` "Title")`, at the start of `rest`.
fn title_end(rest: &str) -> Option<usize> {
    let trimmed = rest.trim_start();
    let space = rest.len().checked_sub(trimmed.len())?;
    if space == 0 {
        return None;
    }
    let close = match trimmed.chars().next()? {
        '"' => '"',
        '\'' => '\'',
        '(' => ')',
        _ => return None,
    };
    let body = trimmed.get(1..)?;
    let end = body.find(close)?;
    let after = body.get(end.checked_add(1)?..)?;
    let after_trimmed = after.trim_start();
    after_trimmed.starts_with(')').then(|| {
        rest.len()
            .saturating_sub(after_trimmed.len())
            .saturating_add(1)
    })
}

/// The first `[text](target)` or `[text](target "title")` in `text`, where the text holds no
/// `]` and the target no space or `)`.
fn next_link(text: &str) -> Option<Link<'_>> {
    let mut from = 0_usize;
    loop {
        let open = from.checked_add(text.get(from..)?.find('[')?)?;
        let after_open = open.checked_add(1)?;
        let close = after_open.checked_add(text.get(after_open..)?.find(']')?)?;
        let paren = close.checked_add(1)?;
        if text.get(paren..)?.starts_with('(') {
            let target_start = paren.checked_add(1)?;
            let rest = text.get(target_start..)?;
            let length = rest
                .find(|c: char| c == ')' || c.is_whitespace())
                .unwrap_or(rest.len());
            let after_target = rest.get(length..)?;
            let tail = if after_target.starts_with(')') {
                Some(1)
            } else {
                title_end(after_target)
            };
            if length > 0
                && let Some(tail) = tail
            {
                return Some(Link {
                    start: open,
                    end: target_start.checked_add(length)?.checked_add(tail)?,
                    text: text.get(after_open..close)?,
                    target: rest.get(..length)?,
                });
            }
        }
        from = after_open;
    }
}

/// The targets of the links in a line, leaving out code spans, where GitHub shows the text as is.
pub fn link_targets(line: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    for (index, segment) in line.split('`').enumerate() {
        if index % 2 == 1 {
            continue;
        }
        let mut rest = segment;
        while let Some(link) = next_link(rest) {
            targets.push(link.target);
            rest = rest.get(link.end..).unwrap_or_default();
        }
    }
    targets
}

/// An ID cited in text, such as `FS-042`, `KC-006a` or `ADR-0007`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cited<'a> {
    pub id: &'a str,
    pub prefix: &'a str,
    /// Byte offset in the line.
    pub start: usize,
}

/// Every ID in `text` whose prefix `known` accepts: two to four upper-case letters, a hyphen, one
/// to four digits and an optional lower-case letter, standing as a word of its own.
pub fn cited_ids<'a>(text: &'a str, known: &dyn Fn(&str) -> bool) -> Vec<Cited<'a>> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut index = 0_usize;
    while index < bytes.len() {
        let previous = index.checked_sub(1).and_then(|i| bytes.get(i));
        let starts_word = previous.is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
        if starts_word
            && bytes.get(index).is_some_and(u8::is_ascii_uppercase)
            && let Some(end) = id_end(bytes, index)
        {
            let prefix_end = index.saturating_add(
                bytes
                    .get(index..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|b| b.is_ascii_uppercase())
                    .count(),
            );
            if let (Some(id), Some(prefix)) = (text.get(index..end), text.get(index..prefix_end))
                && known(prefix)
            {
                found.push(Cited {
                    id,
                    prefix,
                    start: index,
                });
            }
            index = end;
            continue;
        }
        index = index.saturating_add(1);
    }
    found
}

/// The end of an ID starting at `start`, if one starts there.
fn id_end(bytes: &[u8], start: usize) -> Option<usize> {
    let rest = bytes.get(start..)?;
    let letters = rest.iter().take_while(|b| b.is_ascii_uppercase()).count();
    if !(2..=4).contains(&letters) || rest.get(letters) != Some(&b'-') {
        return None;
    }
    let after_hyphen = letters.checked_add(1)?;
    let digits = rest
        .get(after_hyphen..)?
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    if !(1..=4).contains(&digits) {
        return None;
    }
    let mut end = after_hyphen.checked_add(digits)?;
    if rest.get(end).is_some_and(u8::is_ascii_lowercase) {
        end = end.checked_add(1)?;
    }
    if rest
        .get(end)
        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
    {
        return None;
    }
    start.checked_add(end)
}

#[cfg(test)]
mod tests {
    use super::{
        NotATable, anchors, cited_ids, is_separator, lines, link_targets, rows_outside_a_table,
        slug, table_cells,
    };
    use firecraft_testkit::covers;

    #[test]
    fn marks_fenced_lines() {
        covers!("QA-036");
        let text = "a\n```text\n| FS-001 |\n```\nb\n~~~\n```\n~~~\nc";
        let fenced: Vec<bool> = lines(text).iter().map(|line| line.fenced).collect();
        assert_eq!(
            fenced,
            [false, true, true, true, false, true, true, true, false]
        );
    }

    #[test]
    fn splits_table_rows_and_keeps_escaped_pipes() {
        covers!("QA-036");
        assert_eq!(
            table_cells("| FS-001 | a \\| b | M2 | U, C |"),
            Some(vec![
                "FS-001".to_owned(),
                "a | b".to_owned(),
                "M2".to_owned(),
                "U, C".to_owned()
            ])
        );
        assert_eq!(table_cells("not a row"), None);
        assert!(is_separator(&table_cells("| --- | :-: |").unwrap()));
        assert!(!is_separator(&table_cells("| ID | --- |").unwrap()));
    }

    #[test]
    fn finds_rows_that_a_line_of_text_cut_off_from_their_table() {
        covers!("QA-036");
        let outside = |text: &str| rows_outside_a_table(&lines(text));
        let whole = "| ID | Text |\n| --- | --- |\n| A-1 | a |\n| A-2 | b |\n\nA note.\n";
        assert_eq!(outside(whole), []);
        // A blank line and a paragraph between two rows end the table: the rows after it are
        // text.
        let cut = "| ID | Text |\n| --- | --- |\n| A-1 | a |\n\nA note\nof two lines.\n| A-2 | b |\n| A-3 | c |\n";
        assert_eq!(outside(cut), [(7, NotATable::NoHeader)]);
        // A line of text right after a row is a row of the table on GitHub, and so are the rows
        // after it: they are reported all the same, since they are not the table as written.
        let joined = "| ID | Text |\n| --- | --- |\n| A-1 | a |\nA note.\n| A-2 | b |\n";
        assert_eq!(outside(joined), [(5, NotATable::NoHeader)]);
        // A row alone, a header without its separator, and a separator without a header.
        assert_eq!(outside("text\n\n| A-1 | a |\n"), [(3, NotATable::NoHeader)]);
        assert_eq!(
            outside("| ID | Text |\n| A-1 | a |\n"),
            [(1, NotATable::NoHeader)]
        );
        assert_eq!(outside("| --- | --- |\n"), [(1, NotATable::NoHeader)]);
        // A separator with fewer or more cells than the header: no table at all.
        let mismatched = NotATable::Mismatched {
            header: 2,
            separator: 1,
        };
        assert_eq!(
            outside("| ID | Text |\n| --- |\n| A-1 | a |\n"),
            [(1, mismatched)]
        );
        assert_eq!(
            outside("| ID | Text |\n| --- | --- | --- |\n"),
            [(
                1,
                NotATable::Mismatched {
                    header: 2,
                    separator: 3
                }
            )]
        );
        // Without the closing pipe, the cells are the same.
        assert_eq!(outside("| ID | Text\n| --- | --- |\n| A-1 | a\n"), []);
        // A row inside a code fence is an example, not a row.
        let fenced = "```text\n| A-1 | a |\n```\n";
        assert_eq!(outside(fenced), []);
    }

    #[test]
    fn computes_github_anchors() {
        covers!("QA-036");
        assert_eq!(
            slug("7. Protecting the user's data from mistakes"),
            "7-protecting-the-users-data-from-mistakes"
        );
        assert_eq!(
            slug("6. The engine: commands, events, jobs"),
            "6-the-engine-commands-events-jobs"
        );
        assert_eq!(
            slug("`cargo xtask` and [Links](x.md)"),
            "cargo-xtask-and-links"
        );
        assert_eq!(
            slug("012 · Quality engineering"),
            "012--quality-engineering"
        );
        let found = anchors("# A\n## A\n```\n# B\n```\n### A\n");
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["a", "a-1", "a-2"]);
    }

    #[test]
    fn finds_link_targets_outside_code_spans() {
        covers!("QA-036");
        assert_eq!(
            link_targets("See [a](x.md#y), `[b](no.md)` and [c d](https://example.org) [f] (g)."),
            ["x.md#y", "https://example.org"]
        );
        assert_eq!(link_targets("[a](has space.md)"), Vec::<&str>::new());
    }

    #[test]
    fn finds_cited_ids_as_whole_words() {
        covers!("QA-036");
        let known = |prefix: &str| ["FS", "KC", "ADR", "OD"].contains(&prefix);
        let ids: Vec<&str> = cited_ids(
            "FS-042, (KC-006a), ADR-0007; OD-4. XFS-001 FS-0421 FS-01x ZZ-001 aFS-001 FS-001_",
            &known,
        )
        .iter()
        .map(|cited| cited.id)
        .collect();
        // Malformed citations of a known prefix are found too, so that the caller can reject them.
        assert_eq!(
            ids,
            ["FS-042", "KC-006a", "ADR-0007", "OD-4", "FS-0421", "FS-01x"]
        );
    }
}
