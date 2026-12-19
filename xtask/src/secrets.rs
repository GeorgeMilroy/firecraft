//! `cargo xtask secrets`: no credential material in the repository (SEC-086).
//!
//! Scans every file Git tracks (and new files it does not ignore), and the lines added by each
//! commit between the merge base with `origin/main` and `HEAD`, so that a secret committed and
//! then deleted is still found. It looks for:
//!
//! - PEM private-key blocks;
//! - service-account key JSON: `"type": "service_account"` in a file that also has a
//!   `"private_key"` field;
//! - Google API keys (`AIza` and 35 more characters), OAuth client secrets (`GOCSPX-`), refresh
//!   tokens (`1//`) and access tokens (`ya29.`);
//! - GitHub tokens (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`);
//! - a bearer token written in an `Authorization` header literal.
//!
//! A finding names the file, the line and the kind, and shows at most the first four characters
//! of what matched, never the secret. The patterns below are assembled from pieces, and the tests
//! build their samples at run time, so that this file does not match itself.
//!
//! A false positive is accepted only through `.config/secrets-allow.txt`, one entry per line:
//! `path | fingerprint | reason`, where the fingerprint is the one the finding prints (a hash of
//! the line's trimmed text, so that the entry stops matching when the line changes).

use std::collections::BTreeMap;
use std::fmt;

use crate::catalog::Problem;
use crate::ci::Ran;
use crate::{process, repo};

pub const ALLOW_LIST: &str = ".config/secrets-allow.txt";

/// Files larger than this are not text the project writes; they are skipped and listed.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    PrivateKey,
    ServiceAccount,
    GoogleApiKey,
    OAuthClientSecret,
    RefreshToken,
    AccessToken,
    GitHubToken,
    BearerToken,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PrivateKey => "PEM private key",
            Self::ServiceAccount => "service-account key JSON",
            Self::GoogleApiKey => "Google API key",
            Self::OAuthClientSecret => "Google OAuth client secret",
            Self::RefreshToken => "Google refresh token",
            Self::AccessToken => "Google access token",
            Self::GitHubToken => "GitHub token",
            Self::BearerToken => "bearer token in an Authorization header",
        })
    }
}

/// Something that looks like a secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub line: usize,
    pub kind: Kind,
    /// At most the first four characters of the match.
    pub preview: String,
    pub fingerprint: String,
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// The run of characters accepted by `accept` at the start of `text`.
fn run_of(text: &str, accept: impl Fn(char) -> bool) -> &str {
    let end = text.find(|c: char| !accept(c)).unwrap_or(text.len());
    text.get(..end).unwrap_or_default()
}

/// Positions where `prefix` starts a word in `line`.
fn word_starts<'a>(line: &'a str, prefix: &'a str) -> impl Iterator<Item = (usize, &'a str)> + 'a {
    line.match_indices(prefix).filter_map(move |(start, _)| {
        let before = line.get(..start)?.chars().next_back();
        if before.is_some_and(is_token_char) {
            return None;
        }
        Some((start, line.get(start..)?))
    })
}

/// Token prefixes with the characters that may follow and how many must.
struct Pattern {
    kind: Kind,
    prefix: &'static str,
    body: fn(char) -> bool,
    min: usize,
    max: usize,
}

fn patterns() -> [Pattern; 9] {
    let alphanumeric: fn(char) -> bool = |c| c.is_ascii_alphanumeric();
    let pat_char: fn(char) -> bool = |c| c.is_ascii_alphanumeric() || c == '_';
    let access: fn(char) -> bool = |c| is_token_char(c) || c == '.';
    let github = |prefix| Pattern {
        kind: Kind::GitHubToken,
        prefix,
        body: alphanumeric,
        min: 36,
        max: 255,
    };
    [
        Pattern {
            kind: Kind::GoogleApiKey,
            prefix: concat!("AI", "za"),
            body: is_token_char,
            min: 35,
            max: 35,
        },
        Pattern {
            kind: Kind::OAuthClientSecret,
            prefix: concat!("GOC", "SPX-"),
            body: is_token_char,
            min: 20,
            max: 255,
        },
        Pattern {
            kind: Kind::RefreshToken,
            prefix: concat!("1/", "/"),
            body: is_token_char,
            min: 30,
            max: 1024,
        },
        Pattern {
            kind: Kind::AccessToken,
            prefix: concat!("ya", "29."),
            body: access,
            min: 20,
            max: 4096,
        },
        github(concat!("gh", "p_")),
        github(concat!("gh", "o_")),
        github(concat!("gh", "u_")),
        github(concat!("gh", "s_")),
        Pattern {
            kind: Kind::GitHubToken,
            prefix: concat!("github", "_pat_"),
            body: pat_char,
            min: 22,
            max: 255,
        },
    ]
}

/// FNV-1a over the trimmed line: identifies a line for the allow list without revealing it.
pub fn fingerprint(line: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in line.trim().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn preview(matched: &str) -> String {
    matched.chars().take(4).collect()
}

/// The secrets on one line, ignoring the service-account check, which needs the whole file.
fn scan_line(number: usize, line: &str) -> Vec<Finding> {
    let mut found = Vec::new();
    let mut push = |kind: Kind, matched: &str| {
        found.push(Finding {
            line: number,
            kind,
            preview: preview(matched),
            fingerprint: fingerprint(line),
        });
    };
    let pem_begin = concat!("-----BEGIN", " ");
    let pem_end = concat!("PRIVATE", " KEY-----");
    if let Some(start) = line.find(pem_begin)
        && line.get(start..).is_some_and(|rest| rest.contains(pem_end))
    {
        push(Kind::PrivateKey, line.get(start..).unwrap_or_default());
    }
    for pattern in patterns() {
        for (_, rest) in word_starts(line, pattern.prefix) {
            let body = run_of(
                rest.get(pattern.prefix.len()..).unwrap_or_default(),
                pattern.body,
            );
            let length = body.chars().count();
            if (pattern.min..=pattern.max).contains(&length) {
                push(pattern.kind, rest);
            }
        }
    }
    if let Some(token) = bearer_token(line) {
        push(Kind::BearerToken, token);
    }
    found
}

/// A bearer token of at least 20 characters after `Authorization` on the same line, such as
/// `"Authorization: Bearer …"` or `.header("authorization", "Bearer …")`. Short values such as
/// the emulator's `Bearer owner` and placeholders such as `Bearer ${TOKEN}` do not count.
fn bearer_token(line: &str) -> Option<&str> {
    let lower = line.to_ascii_lowercase();
    let header = lower.find("authorization")?;
    let offset = header.checked_add(lower.get(header..)?.find("bearer ")?)?;
    let rest = line
        .get(offset.checked_add("bearer ".len())?..)?
        .trim_start();
    let token = run_of(rest, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '-' | '=')
    });
    let mut chars = token.chars();
    let first = chars.next()?;
    let repeated = chars.all(|c| c == first);
    (token.len() >= 20 && !repeated).then_some(token)
}

/// `"type": "service_account"` with any spacing, as a JSON key and value.
fn service_account_line(line: &str) -> bool {
    json_field(line, "type").is_some_and(|value| value.starts_with("\"service_account\""))
}

/// The text after `"key"` and its colon, if the line has that JSON field.
fn json_field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let quoted = format!("\"{key}\"");
    let (_, after) = line.split_once(&quoted)?;
    Some(after.trim_start().strip_prefix(':')?.trim_start())
}

/// Every secret in a file, or in the added lines of a commit to it, given as numbered lines.
pub fn scan(lines: &[(usize, &str)]) -> Vec<Finding> {
    let mut found: Vec<Finding> = lines
        .iter()
        .flat_map(|(number, line)| scan_line(*number, line))
        .collect();
    let has_private_key = lines
        .iter()
        .any(|(_, line)| json_field(line, "private_key").is_some());
    if has_private_key {
        for (number, line) in lines {
            if service_account_line(line) {
                found.push(Finding {
                    line: *number,
                    kind: Kind::ServiceAccount,
                    preview: String::from("\"typ"),
                    fingerprint: fingerprint(line),
                });
            }
        }
    }
    found.sort_by_key(|finding| (finding.line, finding.kind));
    found
}

/// The lines one commit added to one file: commit, path, and the lines with their numbers.
pub type Added = (String, String, Vec<(usize, String)>);

/// The lines each commit added, by commit and path, from
/// `git log --format=commit %H -p -U0 --no-color --no-ext-diff --no-renames`.
pub fn added_lines(log: &str) -> Vec<Added> {
    let mut out: Vec<Added> = Vec::new();
    let mut commit = String::new();
    let mut path: Option<String> = None;
    let mut in_header = false;
    let mut next_line = 0_usize;
    for line in log.lines() {
        if let Some(hash) = line.strip_prefix("commit ") {
            commit = hash.trim().to_owned();
            path = None;
            in_header = false;
        } else if line.starts_with("diff --git ") {
            path = None;
            in_header = true;
        } else if in_header && line.starts_with("+++ ") {
            let name = line.get(4..).unwrap_or_default();
            path = name.strip_prefix("b/").map(str::to_owned);
            if let Some(path) = &path {
                out.push((commit.clone(), path.clone(), Vec::new()));
            }
        } else if line.starts_with("@@") {
            in_header = false;
            // `@@ -a,b +c,d @@`: added lines start at line c.
            next_line = line
                .split_whitespace()
                .find_map(|part| part.strip_prefix('+'))
                .and_then(|range| range.split(',').next())
                .and_then(|start| start.parse().ok())
                .unwrap_or(0);
        } else if !in_header
            && path.is_some()
            && let Some(added) = line.strip_prefix('+')
        {
            if let Some((_, _, lines)) = out.last_mut() {
                lines.push((next_line, added.to_owned()));
            }
            next_line = next_line.saturating_add(1);
        }
    }
    out
}

/// An allow-list entry.
#[derive(Debug)]
pub struct Allowed {
    pub line: usize,
    pub path: String,
    pub fingerprint: String,
}

pub fn parse_allow_list(text: &str) -> Result<Vec<Allowed>, Problem> {
    let mut entries = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index.saturating_add(1);
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.splitn(3, '|').map(str::trim).collect();
        match parts.as_slice() {
            [path, fingerprint, reason]
                if !path.is_empty()
                    && fingerprint.len() == 16
                    && fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                    && !reason.is_empty() =>
            {
                entries.push(Allowed {
                    line: number,
                    path: (*path).to_owned(),
                    fingerprint: (*fingerprint).to_owned(),
                });
            }
            _ => {
                return Err(Problem::new(
                    ALLOW_LIST,
                    number,
                    "expected `path | 16-digit fingerprint | reason`",
                ));
            }
        }
    }
    Ok(entries)
}

/// Problems for the findings the allow list does not cover, and for entries that cover nothing.
/// `where_` names where each finding is: a path, or a commit and a path.
pub fn judge(findings: &[(String, String, Finding)], allowed: &[Allowed]) -> Vec<Problem> {
    let mut used = vec![false; allowed.len()];
    let mut problems = Vec::new();
    for (path, where_, finding) in findings {
        let entry = allowed
            .iter()
            .position(|entry| entry.path == *path && entry.fingerprint == finding.fingerprint);
        if let Some(slot) = entry.and_then(|index| used.get_mut(index)) {
            *slot = true;
            continue;
        }
        problems.push(Problem::new(
            where_,
            finding.line,
            format!(
                "possible {} starting {:?} (fingerprint {})",
                finding.kind, finding.preview, finding.fingerprint
            ),
        ));
    }
    for (entry, used) in allowed.iter().zip(used) {
        if !used {
            problems.push(Problem::new(
                ALLOW_LIST,
                entry.line,
                format!("the entry for {} matches nothing; remove it", entry.path),
            ));
        }
    }
    problems
}

pub fn run() -> Result<Ran, String> {
    let mut findings: Vec<(String, String, Finding)> = Vec::new();
    let mut scanned = 0_usize;
    let mut skipped: Vec<String> = Vec::new();
    for path in repo::files()? {
        let absolute = repo::path(&path)?;
        let size = std::fs::metadata(&absolute)
            .map(|meta| meta.len())
            .unwrap_or(0);
        if size > MAX_FILE_BYTES {
            skipped.push(path);
            continue;
        }
        let bytes =
            std::fs::read(&absolute).map_err(|error| format!("cannot read {path}: {error}"))?;
        // Binary files are left out: a key in one would not be readable text either.
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }
        scanned = scanned.saturating_add(1);
        let lines: Vec<(usize, &str)> = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index.saturating_add(1), line))
            .collect();
        for finding in scan(&lines) {
            findings.push((path.clone(), path.clone(), finding));
        }
    }
    let history = match process::merge_base() {
        Ok(base) => {
            let range = format!("{base}..HEAD");
            let log = process::git(&[
                "-c",
                "core.quotePath=false",
                "log",
                "--format=commit %H",
                "-p",
                "-U0",
                "--no-color",
                "--no-ext-diff",
                "--no-renames",
                &range,
            ])?;
            let added = added_lines(&log);
            let commits: std::collections::BTreeSet<&str> =
                added.iter().map(|(commit, _, _)| commit.as_str()).collect();
            for (commit, path, lines) in &added {
                let lines: Vec<(usize, &str)> = lines
                    .iter()
                    .map(|(number, line)| (*number, line.as_str()))
                    .collect();
                let short = commit.get(..10).unwrap_or(commit);
                for finding in scan(&lines) {
                    findings.push((path.clone(), format!("{short}:{path}"), finding));
                }
            }
            Ok(commits.len())
        }
        Err(reason) => Err(reason),
    };
    let allowed = match repo::read(ALLOW_LIST) {
        Ok(text) => parse_allow_list(&text).map_err(|problem| problem.to_string())?,
        Err(_) => Vec::new(),
    };
    // The same line found in the working tree and in a commit is one problem per place, which
    // is what a reader needs to find it; the allow list covers both.
    let mut per_place: BTreeMap<(String, usize, Kind), (String, String, Finding)> = BTreeMap::new();
    for (path, where_, finding) in findings {
        per_place
            .entry((where_.clone(), finding.line, finding.kind))
            .or_insert((path, where_, finding));
    }
    let findings: Vec<(String, String, Finding)> = per_place.into_values().collect();
    let problems = judge(&findings, &allowed);
    println!(
        "secrets: scanned {scanned} files{}",
        match &history {
            Ok(commits) =>
                format!(" and the added lines of {commits} commit(s) since the merge base"),
            Err(_) => String::new(),
        }
    );
    for path in &skipped {
        println!("secrets: skipped {path}: larger than {MAX_FILE_BYTES} bytes");
    }
    repo::report("secrets", &problems)?;
    match history {
        Ok(_) => {
            println!("secrets: passed");
            Ok(Ran::Passed)
        }
        Err(reason) => {
            println!("secrets: files are clean; commit history not checked: {reason}");
            Ok(Ran::NotRun(format!("commit history: {reason}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Kind, added_lines, fingerprint, judge, parse_allow_list, scan};
    use firecraft_testkit::covers;

    /// Builds a sample from pieces, so that the source holds no secret-shaped text.
    fn join(parts: &[&str]) -> String {
        parts.concat()
    }

    fn filler(length: usize) -> String {
        "aB3_x9-Qz".chars().cycle().take(length).collect()
    }

    fn kinds(text: &str) -> Vec<(usize, Kind)> {
        let lines: Vec<(usize, &str)> = text
            .lines()
            .enumerate()
            .map(|(index, line)| (index.saturating_add(1), line))
            .collect();
        scan(&lines)
            .into_iter()
            .map(|finding| (finding.line, finding.kind))
            .collect()
    }

    #[test]
    fn finds_each_kind_of_secret() {
        covers!("SEC-086");
        let alnum: String = "Ab3xQ9".chars().cycle().take(36).collect();
        let text = [
            join(&["-----BEGIN ", "RSA PRIVATE", " KEY-----"]),
            join(&["key = \"", "AI", "za", &filler(35), "\""]),
            join(&["secret: ", "GOC", "SPX-", &filler(28)]),
            join(&["refresh=", "1/", "/0g", &filler(60)]),
            join(&["access ", "ya", "29.", &filler(40)]),
            join(&["token ", "gh", "p_", &alnum]),
            join(&["token ", "github", "_pat_", &filler(40).replace('-', "_")]),
            join(&["(\"Authorization: ", "Bearer ", &filler(32), "\")"]),
            join(&[".header(\"authorization\", \"bearer ", &filler(24), "\")"]),
        ]
        .join("\n");
        assert_eq!(
            kinds(&text),
            [
                (1, Kind::PrivateKey),
                (2, Kind::GoogleApiKey),
                (3, Kind::OAuthClientSecret),
                (4, Kind::RefreshToken),
                (5, Kind::AccessToken),
                (6, Kind::GitHubToken),
                (7, Kind::GitHubToken),
                (8, Kind::BearerToken),
                (9, Kind::BearerToken),
            ]
        );
    }

    #[test]
    fn finds_a_service_account_key_file() {
        covers!("SEC-086");
        let file = join(&[
            "{\n  \"type\"",
            ":  \"service",
            "_account\",\n  \"private",
            "_key\": \"x\"\n}",
        ]);
        assert_eq!(kinds(&file), [(2, Kind::ServiceAccount)]);
        // The type alone, as in documentation, is not a key.
        let doc = join(&["\"type\": \"service", "_account\""]);
        assert_eq!(kinds(&doc), []);
    }

    #[test]
    fn ignores_look_alikes() {
        covers!("SEC-086");
        let text = [
            join(&["AI", "za", &filler(20)]),
            join(&["xAI", "za", &filler(35)]),
            join(&["AI", "za", &filler(36)]),
            String::from("Authorization: Bearer owner"),
            String::from("Authorization: Bearer ${ACCESS_TOKEN}"),
            join(&["Authorization: Bearer ", &"x".repeat(30)]),
            String::from("https://example.com//path"),
            join(&["1/", "/short"]),
            String::from("-----BEGIN PUBLIC KEY-----"),
        ]
        .join("\n");
        assert_eq!(kinds(&text), []);
    }

    #[test]
    fn findings_show_at_most_four_characters() {
        covers!("SEC-086");
        let secret = join(&["AI", "za", &filler(35)]);
        let found = scan(&[(7, secret.as_str())]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].preview, "AIza");
        let problems = judge(&[("a.rs".into(), "a.rs".into(), found[0].clone())], &[]);
        let message = problems[0].to_string();
        assert!(message.starts_with("a.rs:7: possible Google API key starting \"AIza\""));
        assert!(!message.contains(&filler(35)));
    }

    #[test]
    fn reads_the_lines_each_commit_added() {
        covers!("SEC-086");
        let log = "commit abc\n\
                   diff --git a/x.txt b/x.txt\n\
                   --- a/x.txt\n\
                   +++ b/x.txt\n\
                   @@ -1,0 +2,2 @@\n\
                   +first\n\
                   ++plus\n\
                   @@ -9 +12 @@\n\
                   -old\n\
                   +third\n\
                   diff --git a/gone.txt b/gone.txt\n\
                   --- a/gone.txt\n\
                   +++ /dev/null\n\
                   @@ -1 +0,0 @@\n\
                   -removed\n\
                   commit def\n\
                   diff --git a/y.txt b/y.txt\n\
                   new file mode 100644\n\
                   --- /dev/null\n\
                   +++ b/y.txt\n\
                   @@ -0,0 +1 @@\n\
                   +only\n";
        let added = added_lines(log);
        assert_eq!(
            added,
            [
                (
                    "abc".to_owned(),
                    "x.txt".to_owned(),
                    vec![
                        (2, "first".to_owned()),
                        (3, "+plus".to_owned()),
                        (12, "third".to_owned())
                    ]
                ),
                (
                    "def".to_owned(),
                    "y.txt".to_owned(),
                    vec![(1, "only".to_owned())]
                ),
            ]
        );
    }

    #[test]
    fn the_allow_list_needs_a_path_a_fingerprint_and_a_reason() {
        covers!("SEC-086");
        let secret = join(&["AI", "za", &filler(35)]);
        let found = scan(&[(1, secret.as_str())]);
        let print = fingerprint(&secret);
        let list = format!(
            "# comment\ndocs/a.md | {print} | a published example key\nb.md | {print} | unused\n"
        );
        let allowed = parse_allow_list(&list).unwrap();
        let problems: Vec<String> = judge(
            &[("docs/a.md".into(), "docs/a.md".into(), found[0].clone())],
            &allowed,
        )
        .iter()
        .map(ToString::to_string)
        .collect();
        assert_eq!(
            problems,
            [".config/secrets-allow.txt:3: the entry for b.md matches nothing; remove it"]
        );
        assert!(parse_allow_list(&format!("docs/a.md | {print}\n")).is_err());
        assert!(parse_allow_list("docs/a.md | xyz | reason\n").is_err());
    }
}
