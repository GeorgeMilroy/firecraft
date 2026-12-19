//! Reading the JUnit XML report that nextest writes (`.config/nextest.toml`, profile `ci`).
//!
//! Only the structure nextest produces is read: `testsuite` elements named by test binary, each
//! with `testcase` elements whose children `failure`, `error`, `skipped`, `flakyFailure` and
//! `rerunFailure` give the outcome. A small scanner is enough for that, and it skips comments,
//! CDATA sections and text, so that test output cannot be mistaken for an element.

use std::collections::BTreeMap;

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
                    format!(
                        "unterminated `{}`",
                        rest.chars().take(20).collect::<String>()
                    )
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

/// Reads the outcome of every test case, keyed `binary test::path`.
pub fn parse(xml: &str) -> Result<Results, String> {
    let mut results = Results::new();
    let mut suite: Option<String> = None;
    let mut case: Option<(String, Outcome)> = None;
    for tag in tags(xml)? {
        match (tag.name, tag.closing) {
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
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::{Outcome, parse};
    use firecraft_testkit::covers;

    #[test]
    fn reads_outcomes_by_binary_and_test_name() {
        covers!("QA-030");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="5">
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
    fn rejects_broken_reports() {
        covers!("QA-030");
        assert!(parse("<testsuite name=\"x\"><testcase name=\"y\">").is_err());
        assert!(parse("<testcase name=\"y\"/>").is_err());
        assert!(parse("<testsuite name=\"x\"><!-- open").is_err());
    }
}
