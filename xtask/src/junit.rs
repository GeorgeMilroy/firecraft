//! Reading the JUnit XML reports that nextest writes (`.config/nextest.toml`, one per profile).
//!
//! Only the structure nextest produces is read: `testsuite` elements named by test binary, each
//! with `testcase` elements whose children `failure`, `error`, `skipped`, `flakyFailure` and
//! `rerunFailure` give the outcome. A small scanner is enough for that, and it skips comments,
//! CDATA sections and text, so that test output cannot be mistaken for an element.

use std::collections::BTreeMap;

use crate::yaml::printable;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    /// Ignored or filtered out: it does not count.
    Skipped,
    /// Passed only after a retry. QA-070 treats it as a defect, so it does not count as passing.
    Flaky,
}

/// Outcomes by `binary test::path`.
pub type Results = BTreeMap<String, Outcome>;

/// A start, end or empty-element tag.
struct Tag<'a> {
    name: &'a str,
    attributes: &'a str,
    closing: bool,
    empty: bool,
    /// The document after the tag.
    after: &'a str,
}

/// Every tag in document order.
fn tags(xml: &str) -> Result<Vec<Tag<'_>>, String> {
    let mut found = Vec::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = rest.get(open..).unwrap_or_default();
        let skip_to = |rest: &str, end: &str| -> Result<usize, String> {
            rest.find(end)
                .and_then(|at| at.checked_add(end.len()))
                .ok_or_else(|| {
                    let start: String = rest.chars().take(20).collect();
                    format!("unterminated `{}`", printable(&start))
                })
        };
        let consumed = if rest.starts_with("<!--") {
            skip_to(rest, "-->")?
        } else if rest.starts_with("<![CDATA[") {
            skip_to(rest, "]]>")?
        } else if rest.starts_with("<?") || rest.starts_with("<!") {
            skip_to(rest, ">")?
        } else {
            let end = skip_to(rest, ">")?;
            let inner = rest.get(1..end.saturating_sub(1)).unwrap_or_default();
            let closing = inner.starts_with('/');
            let inner = inner.trim_start_matches('/');
            let empty = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let name_end = inner.find(char::is_whitespace).unwrap_or(inner.len());
            found.push(Tag {
                name: inner.get(..name_end).unwrap_or_default(),
                attributes: inner.get(name_end..).unwrap_or_default(),
                closing,
                empty,
                after: rest.get(end..).unwrap_or_default(),
            });
            end
        };
        rest = rest.get(consumed..).unwrap_or_default();
    }
    Ok(found)
}

/// The value of attribute `name`, unescaped.
fn attribute(attributes: &str, name: &str) -> Option<String> {
    let mut rest = attributes;
    loop {
        let rest_trimmed = rest.trim_start();
        let eq = rest_trimmed.find('=')?;
        let key = rest_trimmed.get(..eq)?.trim();
        let value_part = rest_trimmed.get(eq.checked_add(1)?..)?.trim_start();
        let quote = value_part.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let body = value_part.get(1..)?;
        let close = body.find(quote)?;
        if key == name {
            return unescape(body.get(..close)?);
        }
        rest = body.get(close.checked_add(1)?..)?;
    }
}

fn unescape(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(rest.get(..amp)?);
        let after = rest.get(amp.checked_add(1)?..)?;
        let semi = after.find(';')?;
        let entity = after.get(..semi)?;
        let c = match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let number = entity.strip_prefix('#')?;
                let code = match number.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)?
            }
        };
        out.push(c);
        rest = after.get(semi.checked_add(1)?..)?;
    }
    out.push_str(rest);
    Some(out)
}

/// The most lines of a failure's text that [`failures`] adds to its message.
const DETAIL_LINES: usize = 8;

/// What a test printed after the line that says where it panicked, up to the first blank line or
/// the stack trace: the panic's own message. `after` is the document after the failure's tag;
/// the text is looked for in the rest of that test case, whether nextest put it in the failure
/// element or in the captured output.
fn detail(after: &str) -> String {
    let end = after.find("</testcase").unwrap_or(after.len());
    let scope = after.get(..end).unwrap_or_default();
    let text = unescape(scope).unwrap_or_else(|| scope.to_owned());
    let mut lines = text
        .lines()
        .skip_while(|line| !line.contains("panicked at"));
    // The message attribute already holds this line.
    let _ = lines.next();
    lines
        .map(str::trim)
        .take_while(|line| {
            !line.is_empty()
                && !line.starts_with("stack backtrace")
                && !line.starts_with("note: ")
                && !line.starts_with('<')
                && !line.starts_with("]]>")
        })
        .take(DETAIL_LINES)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The failed test cases of a report, keyed like [`parse`], each with the message of its failure
/// (nextest puts the place of the panic there) and the first lines of what the panic said. A
/// report that cannot be read gives none: this feeds a pointer for people, not a verdict, which
/// [`parse`] gives.
pub fn failures(xml: &str) -> Vec<(String, String)> {
    let Ok(tags) = tags(xml) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut suite = String::new();
    let mut case = String::new();
    for tag in tags.iter().filter(|tag| !tag.closing) {
        match tag.name {
            "testsuite" => suite = attribute(tag.attributes, "name").unwrap_or_default(),
            "testcase" => case = attribute(tag.attributes, "name").unwrap_or_default(),
            "failure" | "error" => {
                let mut message = attribute(tag.attributes, "message")
                    .or_else(|| attribute(tag.attributes, "type"))
                    .unwrap_or_default();
                let detail = detail(tag.after);
                if !detail.is_empty() {
                    message.push('\n');
                    message.push_str(&detail);
                }
                found.push((format!("{suite} {case}"), message));
            }
            _ => {}
        }
    }
    found
}

/// Reads the outcome of every test case, keyed `binary test::path`.
///
/// The report must be complete: a run that was killed or ran out of disk can leave a file cut
/// off after a whole test case, which would otherwise pass with part of the results. So the root
/// element must be closed, and the number of tests it declares must be the number of cases read.
///
/// Another program wrote the report, and what is quoted of it in an error is shown escaped.
pub fn parse(xml: &str) -> Result<Results, String> {
    let mut results = Results::new();
    let mut suite: Option<String> = None;
    let mut case: Option<(String, Outcome)> = None;
    let mut declared: Option<usize> = None;
    let mut closed = false;
    let mut cases = 0_usize;
    for tag in tags(xml)? {
        if tag.name == "testcase" && !tag.closing {
            cases = cases.saturating_add(1);
        }
        match (tag.name, tag.closing) {
            ("testsuites", false) => {
                let tests = attribute(tag.attributes, "tests")
                    .ok_or("the testsuites element does not declare its number of tests")?;
                declared = Some(
                    tests
                        .parse()
                        .map_err(|_| format!("the testsuites element declares {tests:?} tests"))?,
                );
            }
            ("testsuites", true) => closed = true,
            ("testsuite", false) => {
                suite = Some(
                    attribute(tag.attributes, "name").ok_or("a testsuite element has no name")?,
                );
            }
            ("testsuite", true) => suite = None,
            ("testcase", false) => {
                let binary = suite
                    .clone()
                    .ok_or("a testcase stands outside a testsuite")?;
                let name =
                    attribute(tag.attributes, "name").ok_or("a testcase element has no name")?;
                let key = format!("{binary} {name}");
                if tag.empty {
                    results.insert(key, Outcome::Passed);
                } else {
                    case = Some((key, Outcome::Passed));
                }
            }
            ("testcase", true) => {
                if let Some((key, outcome)) = case.take() {
                    results.insert(key, outcome);
                }
            }
            ("failure" | "error", false) => {
                if let Some((_, outcome)) = case.as_mut() {
                    *outcome = Outcome::Failed;
                }
            }
            ("skipped", false) => {
                if let Some((_, outcome)) = case.as_mut() {
                    *outcome = Outcome::Skipped;
                }
            }
            ("flakyFailure" | "flakyError" | "rerunFailure" | "rerunError", false) => {
                if let Some((_, outcome)) = case.as_mut()
                    && *outcome == Outcome::Passed
                {
                    *outcome = Outcome::Flaky;
                }
            }
            _ => {}
        }
    }
    if case.is_some() {
        return Err(String::from("a testcase element is not closed"));
    }
    if !closed {
        return Err(String::from(
            "the report is incomplete: the closing </testsuites> is missing",
        ));
    }
    match declared {
        Some(declared) if declared == cases => Ok(results),
        Some(declared) => Err(format!(
            "the report is incomplete: it declares {declared} tests but holds {cases}"
        )),
        None => Err(String::from("the report has no testsuites element")),
    }
}

/// Merges the results of several reports. A test that failed, or passed only on a retry, in any
/// of them keeps that outcome; one that passed in any of them and failed in none passed.
pub fn merge(into: &mut Results, from: Results) {
    let rank = |outcome: Outcome| match outcome {
        Outcome::Skipped => 0,
        Outcome::Passed => 1,
        Outcome::Flaky => 2,
        Outcome::Failed => 3,
    };
    for (name, outcome) in from {
        let entry = into.entry(name).or_insert(outcome);
        if rank(outcome) > rank(*entry) {
            *entry = outcome;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, failures, parse};
    use firecraft_testkit::covers;

    #[test]
    fn reads_outcomes_by_binary_and_test_name() {
        covers!("QA-030");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="4">
    <testsuite name="xtask::bin/xtask" tests="3">
        <testcase name="layers::tests::passes" classname="xtask::bin/xtask" time="0.011"/>
        <testcase name="layers::tests::fails" classname="xtask::bin/xtask">
            <failure type="test failure">thread panicked</failure>
            <system-out><![CDATA[<failure> in output is not an element]]></system-out>
        </testcase>
        <testcase name="tests::ignored" classname="xtask::bin/xtask"><skipped/></testcase>
    </testsuite>
    <!-- <testcase name="commented"/> -->
    <testsuite name='firecraft-model'>
        <testcase name="a &amp; b&#x3a;&#58;c" time="0.1">
            <flakyFailure message="first try failed"/>
            <system-out>&lt;error&gt;</system-out>
        </testcase>
    </testsuite>
</testsuites>
"#;
        let results = parse(xml).unwrap();
        let found: Vec<(&str, Outcome)> = results
            .iter()
            .map(|(name, outcome)| (name.as_str(), *outcome))
            .collect();
        assert_eq!(
            found,
            [
                ("firecraft-model a & b::c", Outcome::Flaky),
                ("xtask::bin/xtask layers::tests::fails", Outcome::Failed),
                ("xtask::bin/xtask layers::tests::passes", Outcome::Passed),
                ("xtask::bin/xtask tests::ignored", Outcome::Skipped),
            ]
        );
    }

    #[test]
    fn failures_carry_the_test_and_the_message_of_its_failure() {
        covers!("QA-093");
        let xml = r#"<?xml version="1.0"?>
<testsuites tests="3">
  <testsuite name="firecraft-ui::gallery" tests="2">
    <testcase name="the_gallery_matches" classname="firecraft-ui::gallery">
      <failure message="thread &apos;main&apos; panicked at a.rs:1:2:&#10;3 pixels differ" type="test failure with exit code 101">text that &lt;is&gt; skipped</failure>
    </testcase>
    <testcase name="passes" classname="firecraft-ui::gallery"/>
  </testsuite>
  <testsuite name="firecraft-model" tests="1">
    <testcase name="log::tests::hangs"><error type="test timeout"/></testcase>
  </testsuite>
</testsuites>"#;
        assert_eq!(
            failures(xml),
            [
                (
                    String::from("firecraft-ui::gallery the_gallery_matches"),
                    String::from("thread 'main' panicked at a.rs:1:2:\n3 pixels differ")
                ),
                (
                    String::from("firecraft-model log::tests::hangs"),
                    String::from("test timeout")
                ),
            ]
        );
        assert!(failures("<testsuites><!-- cut").is_empty());
    }

    #[test]
    fn a_failure_carries_what_the_panic_said_wherever_the_report_holds_it() {
        covers!("QA-093");
        // The text in the failure element, as nextest writes a failed test.
        let in_the_failure = r#"<testsuites tests="1">
  <testsuite name="firecraft-testkit::web" tests="1">
    <testcase name="the_app_starts">
      <failure message="thread &apos;the_app_starts&apos; panicked at tests/web.rs:56:26" type="test failure">thread &apos;the_app_starts&apos; panicked at tests/web.rs:56:26:
called `Result::unwrap()` on an `Err` value: "chromedriver did not become ready"
second line of the message

stack backtrace:
   0: rust_begin_unwind
</failure>
    </testcase>
  </testsuite>
</testsuites>"#;
        assert_eq!(
            failures(in_the_failure),
            [(
                String::from("firecraft-testkit::web the_app_starts"),
                String::from(
                    "thread 'the_app_starts' panicked at tests/web.rs:56:26\n\
                     called `Result::unwrap()` on an `Err` value: \"chromedriver did not become \
                     ready\"\nsecond line of the message"
                )
            )]
        );
        // The text only in the captured output of the test case, and cut at the stack trace.
        let in_the_output = r#"<testsuites tests="2">
  <testsuite name="b" tests="2">
    <testcase name="first">
      <failure message="thread &apos;first&apos; panicked at a.rs:1:2" type="test failure"/>
      <system-err>running 1 test
thread &apos;first&apos; panicked at a.rs:1:2:
no start mark
stack backtrace:
   0: x
</system-err>
    </testcase>
    <testcase name="second">
      <failure message="other" type="test failure">thread &apos;second&apos; panicked at b.rs:3:4:
not the first test&apos;s text
</failure>
    </testcase>
  </testsuite>
</testsuites>"#;
        assert_eq!(
            failures(in_the_output),
            [
                (
                    String::from("b first"),
                    String::from("thread 'first' panicked at a.rs:1:2\nno start mark")
                ),
                (
                    String::from("b second"),
                    String::from("other\nnot the first test's text")
                ),
            ]
        );
    }

    #[test]
    fn rejects_broken_reports() {
        covers!("QA-030");
        assert!(parse("<testsuite name=\"x\"><testcase name=\"y\">").is_err());
        assert!(parse("<testcase name=\"y\"/>").is_err());
        assert!(parse("<testsuite name=\"x\"><!-- open").is_err());
    }

    #[test]
    fn what_an_error_quotes_of_a_report_starts_no_line() {
        covers!("QA-030", "QA-093");
        let error = parse("<testsuites\n::error::q\r::notice::r").unwrap_err();
        assert_eq!(error, r"unterminated `<testsuites\n::error:`");
        let error = parse("<testsuites tests=\"1&#10;::error::q\">").unwrap_err();
        assert!(!error.contains('\n'), "{error:?}");
    }

    #[test]
    fn rejects_a_report_cut_off_after_a_whole_case() {
        covers!("QA-030");
        let whole = "<testsuites tests=\"2\">\n<testsuite name=\"x\">\n<testcase name=\"a\"/>\n\
                     <testcase name=\"b\"/>\n</testsuite>\n</testsuites>\n";
        assert_eq!(parse(whole).map(|results| results.len()), Ok(2));
        let cut = whole
            .get(..whole.find("<testcase name=\"b\"").unwrap())
            .unwrap();
        assert_eq!(
            parse(cut),
            Err(String::from(
                "the report is incomplete: the closing </testsuites> is missing"
            ))
        );
        let short = whole.replace("<testcase name=\"b\"/>\n", "");
        assert_eq!(
            parse(&short),
            Err(String::from(
                "the report is incomplete: it declares 2 tests but holds 1"
            ))
        );
        assert!(parse(&whole.replace(" tests=\"2\"", "")).is_err());
    }

    #[test]
    fn merging_keeps_the_worst_outcome_of_a_test() {
        covers!("QA-030", "QA-070");
        let mut results: super::Results = [
            ("a".to_owned(), Outcome::Passed),
            ("b".to_owned(), Outcome::Skipped),
            ("c".to_owned(), Outcome::Failed),
        ]
        .into_iter()
        .collect();
        super::merge(
            &mut results,
            [
                ("a".to_owned(), Outcome::Flaky),
                ("b".to_owned(), Outcome::Passed),
                ("c".to_owned(), Outcome::Passed),
                ("d".to_owned(), Outcome::Passed),
            ]
            .into_iter()
            .collect(),
        );
        let found: Vec<Outcome> = results.values().copied().collect();
        assert_eq!(
            found,
            [
                Outcome::Flaky,
                Outcome::Passed,
                Outcome::Failed,
                Outcome::Passed
            ]
        );
    }
}
