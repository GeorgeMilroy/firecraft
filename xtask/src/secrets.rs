//! `cargo xtask secrets`: no credential material in the repository (SEC-086).
//!
//! Scans every file Git tracks (and new files it does not ignore), and the lines added by each
//! commit of a range, so that a secret committed and then deleted is still found. It looks for:
//!
//! - PEM private-key blocks, whatever words come before `PRIVATE KEY` (`RSA`, `ENCRYPTED`,
//!   `PGP … BLOCK`), also with the header split over two lines, and the base64 form of a PEM
//!   header, as a key pasted into a Kubernetes secret or a JSON value appears;
//! - service-account key JSON: `"type": "service_account"` in a file that also has a
//!   `"private_key"` field;
//! - Google API keys (`AIza` and 35 more characters), OAuth client secrets (`GOCSPX-`), refresh
//!   tokens (`1//`, also URL-encoded as `1%2F%2F`) and access tokens (`ya29.`);
//! - GitHub tokens (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`);
//! - a bearer token after `Authorization`, with any white space between `Bearer` and the token,
//!   a line break included, and the value also on the line after the header name.
//!
//! Every file is read as bytes, whatever its encoding: UTF-16 is decoded when a byte-order mark
//! says so or when every second byte of its start is NUL (as Windows PowerShell 5 writes text);
//! anything else is read as UTF-8, with invalid bytes replaced, so that one NUL or Latin-1 byte
//! cannot hide a file. Files are read in chunks, of any size; a line longer than the window is
//! scanned in overlapping windows, so that a secret across a chunk boundary is still found. The
//! history is read with `--text`, so that a file Git calls binary is still scanned, and each
//! added line that holds NUL bytes is also scanned with them removed, which reads UTF-16 text.
//!
//! A finding names the file, the line and the kind, and shows at most the fixed prefix of what
//! matched, never the secret; a bearer token shows nothing but its kind. The patterns below are
//! assembled from pieces, and the tests build their samples at run time, so that this file does
//! not match itself.
//!
//! The range of commits is, by default, those since the merge base with `origin/main`. It can be
//! given from outside, as continuous integration does for a push: `--since <revision>`, or the
//! environment variable `XTASK_SECRETS_SINCE`, makes it `<revision>..HEAD`; an all-zero hash (a
//! push that creates a branch) or a revision this clone does not have means the whole history
//! reachable from `HEAD`, and the output says so. Merge commits are scanned against their first
//! parent, so that a file added while resolving a merge is seen too.
//!
//! A false positive is accepted only through `.config/secrets-allow.txt`, one entry per line:
//! `path | fingerprint | reason`, where the fingerprint is the one the finding prints (a hash of
//! the line's trimmed text, so that the entry stops matching when the line changes).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Read;
use std::path::Path;

use crate::catalog::Problem;
use crate::ci::Ran;
use crate::{process, repo};

pub const ALLOW_LIST: &str = ".config/secrets-allow.txt";

/// The environment variable that gives the start of the range when `--since` is not given.
pub const SINCE_VARIABLE: &str = "XTASK_SECRETS_SINCE";

/// How much of a file is read at a time.
const CHUNK_BYTES: usize = 1 << 20;
/// The longest stretch of one line scanned at once. A longer line is scanned in windows of this
/// size that overlap by [`overlap`], which is longer than any secret the patterns accept.
const WINDOW_BYTES: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    PrivateKey,
    EncodedPrivateKey,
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
            Self::EncodedPrivateKey => "base64-encoded PEM block",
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
    /// The fixed prefix of the match, which is not secret; empty for a bearer token, which has
    /// none.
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

fn patterns() -> [Pattern; 12] {
    let alphanumeric: fn(char) -> bool = |c| c.is_ascii_alphanumeric();
    let pat_char: fn(char) -> bool = |c| c.is_ascii_alphanumeric() || c == '_';
    let access: fn(char) -> bool = |c| is_token_char(c) || c == '.';
    let base64: fn(char) -> bool = |c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=');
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
        // The same token URL-encoded, as it appears in a form body or a query string.
        Pattern {
            kind: Kind::RefreshToken,
            prefix: concat!("1%2", "F%2F"),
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
        github(concat!("gh", "r_")),
        Pattern {
            kind: Kind::GitHubToken,
            prefix: concat!("github", "_pat_"),
            body: pat_char,
            min: 22,
            max: 255,
        },
        // `-----BEGIN` in base64: the start of any PEM block, encoded.
        Pattern {
            kind: Kind::EncodedPrivateKey,
            prefix: concat!("LS0tLS1", "CRUdJTi"),
            body: base64,
            min: 0,
            max: usize::MAX,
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

const PEM_BEGIN: &str = concat!("-----", "BEGIN");
const PEM_PRIVATE: &str = concat!("PRIVATE", " KEY");

/// Whether `rest`, the text after `-----BEGIN`, names a private key: `PRIVATE KEY` after any
/// words, followed by the dashes or by ` BLOCK`.
fn names_private_key(rest: &str) -> bool {
    rest.match_indices(PEM_PRIVATE).any(|(at, _)| {
        let after = rest
            .get(at.saturating_add(PEM_PRIVATE.len())..)
            .unwrap_or_default();
        after.starts_with("-----") || after.starts_with(" BLOCK") || after.trim().is_empty()
    })
}

/// A bearer token value: at least 20 characters of a token, not one character repeated. Short
/// values such as the emulator's `Bearer owner` and placeholders such as `Bearer ${TOKEN}` do not
/// count.
fn bearer_value(text: &str) -> bool {
    let token = run_of(text, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '+' | '/' | '-' | '=')
    });
    let mut chars = token.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let repeated = chars.all(|c| c == first);
    token.len() >= 20 && !repeated
}

/// The positions just after each `bearer` word in a lower-cased line, at or after `from`.
fn bearer_words(lower: &str, from: usize) -> Vec<usize> {
    lower
        .match_indices("bearer")
        .filter(|(at, _)| *at >= from)
        .filter(|(at, _)| {
            let before = lower.get(..*at).and_then(|text| text.chars().next_back());
            !before.is_some_and(|c| c.is_ascii_alphanumeric())
        })
        .map(|(at, word)| at.saturating_add(word.len()))
        .filter(|end| {
            lower
                .get(*end..)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        })
        .collect()
}

/// Scans numbered lines one at a time, keeping the little state that secrets spread over two
/// lines need, and the service-account check, which needs the whole file.
#[derive(Debug, Default)]
pub struct Scanner {
    found: Vec<Finding>,
    has_private_key_field: bool,
    service_account_lines: Vec<(usize, String)>,
    /// The previous line named `Authorization` but gave no `Bearer` value.
    pending_authorization: bool,
    /// The previous line ended with `Authorization … Bearer`: the token may start this one.
    pending_bearer: Option<(usize, String)>,
    /// The previous line ended in a PEM header without `PRIVATE KEY`.
    pending_pem: Option<(usize, String)>,
}

impl Scanner {
    fn push(&mut self, line: usize, kind: Kind, preview: &str, fingerprint: String) {
        self.found.push(Finding {
            line,
            kind,
            preview: preview.to_owned(),
            fingerprint,
        });
    }

    /// Scans one line.
    pub fn line(&mut self, number: usize, line: &str) {
        let print = fingerprint(line);
        self.private_keys(number, line, &print);
        for pattern in patterns() {
            for (_, rest) in word_starts(line, pattern.prefix) {
                let body = run_of(
                    rest.get(pattern.prefix.len()..).unwrap_or_default(),
                    pattern.body,
                );
                let length = body.chars().count();
                if (pattern.min..=pattern.max).contains(&length) {
                    self.push(number, pattern.kind, pattern.prefix, print.clone());
                }
            }
        }
        self.bearer(number, line, &print);
        if json_field(line, "private_key").is_some() {
            self.has_private_key_field = true;
        }
        if service_account_line(line) {
            self.service_account_lines.push((number, print));
        }
    }

    fn private_keys(&mut self, number: usize, line: &str, print: &str) {
        if let Some((first, first_print)) = self.pending_pem.take()
            && line.trim_start().starts_with(PEM_PRIVATE)
        {
            self.push(first, Kind::PrivateKey, PEM_BEGIN, first_print);
        }
        if let Some(start) = line.find(PEM_BEGIN) {
            let rest = line
                .get(start.saturating_add(PEM_BEGIN.len())..)
                .unwrap_or_default();
            if names_private_key(rest) {
                self.push(number, Kind::PrivateKey, PEM_BEGIN, print.to_owned());
            } else if !rest.contains("-----") {
                // The header goes on on the next line.
                self.pending_pem = Some((number, print.to_owned()));
            }
        }
    }

    fn bearer(&mut self, number: usize, line: &str, print: &str) {
        if let Some((first, first_print)) = self.pending_bearer.take() {
            if bearer_value(line.trim_start()) {
                self.push(first, Kind::BearerToken, "", first_print);
            }
            return;
        }
        let lower = line.to_ascii_lowercase();
        let header = lower.find("authorization");
        let from = match (header, self.pending_authorization) {
            (Some(at), _) => at,
            (None, true) => 0,
            (None, false) => return,
        };
        self.pending_authorization = false;
        let words = bearer_words(&lower, from);
        if words.is_empty() {
            // `Authorization:` with the value on the next line.
            self.pending_authorization = header.is_some();
            return;
        }
        for end in words {
            let rest = line.get(end..).unwrap_or_default().trim_start();
            if rest.is_empty() {
                self.pending_bearer = Some((number, print.to_owned()));
            } else if bearer_value(rest) {
                self.push(number, Kind::BearerToken, "", print.to_owned());
            }
        }
    }

    /// Every finding, sorted by line and kind.
    pub fn finish(mut self) -> Vec<Finding> {
        if self.has_private_key_field {
            for (number, print) in std::mem::take(&mut self.service_account_lines) {
                self.push(number, Kind::ServiceAccount, "\"type\"", print);
            }
        }
        self.found
            .sort_by_key(|finding| (finding.line, finding.kind));
        self.found
    }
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
    let mut scanner = Scanner::default();
    for (number, line) in lines {
        scanner.line(*number, line);
    }
    scanner.finish()
}

/// How a file's bytes are text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// How many bytes of a file's start decide whether it is UTF-16 without a byte-order mark.
const SNIFF_BYTES: usize = 64;

/// The encoding of a file from its first bytes, and the length of its byte-order mark.
pub fn detect(head: &[u8]) -> (Encoding, usize) {
    match head {
        [0xEF, 0xBB, 0xBF, ..] => (Encoding::Utf8, 3),
        [0xFF, 0xFE, ..] => (Encoding::Utf16Le, 2),
        [0xFE, 0xFF, ..] => (Encoding::Utf16Be, 2),
        _ => {
            let sample = head.get(..head.len().min(SNIFF_BYTES)).unwrap_or_default();
            let (pairs, _) = sample.as_chunks::<2>();
            let plainly = |nul: usize, text: usize| {
                pairs.len() >= 2
                    && pairs.iter().all(|pair| {
                        pair.get(nul) == Some(&0) && pair.get(text).is_some_and(|b| *b != 0)
                    })
            };
            if plainly(1, 0) {
                (Encoding::Utf16Le, 0)
            } else if plainly(0, 1) {
                (Encoding::Utf16Be, 0)
            } else {
                (Encoding::Utf8, 0)
            }
        }
    }
}

/// Turns chunks of bytes into text, keeping a character cut by a chunk boundary for the next.
struct Decoder {
    encoding: Encoding,
    carry: Vec<u8>,
}

impl Decoder {
    fn decode(&mut self, data: &[u8]) -> String {
        self.carry.extend_from_slice(data);
        let carry = std::mem::take(&mut self.carry);
        let mut out = String::new();
        match self.encoding {
            Encoding::Utf8 => {
                let mut rest: &[u8] = &carry;
                loop {
                    match std::str::from_utf8(rest) {
                        Ok(text) => {
                            out.push_str(text);
                            rest = &[];
                            break;
                        }
                        Err(error) => {
                            let valid = error.valid_up_to();
                            let good = rest.get(..valid).unwrap_or_default();
                            out.push_str(std::str::from_utf8(good).unwrap_or_default());
                            match error.error_len() {
                                Some(length) => {
                                    out.push(char::REPLACEMENT_CHARACTER);
                                    rest = rest
                                        .get(valid.saturating_add(length)..)
                                        .unwrap_or_default();
                                }
                                // A character that the next chunk completes.
                                None => {
                                    rest = rest.get(valid..).unwrap_or_default();
                                    break;
                                }
                            }
                        }
                    }
                }
                self.carry = rest.to_vec();
            }
            Encoding::Utf16Le | Encoding::Utf16Be => {
                let (pairs, odd) = carry.as_chunks::<2>();
                let mut units: Vec<u16> = pairs
                    .iter()
                    .map(|bytes| {
                        let bytes = *bytes;
                        if self.encoding == Encoding::Utf16Le {
                            u16::from_le_bytes(bytes)
                        } else {
                            u16::from_be_bytes(bytes)
                        }
                    })
                    .collect();
                let odd = odd.to_vec();
                // A high surrogate whose partner is in the next chunk waits for it.
                let held = units
                    .last()
                    .filter(|unit| (0xD800..=0xDBFF).contains(*unit))
                    .copied();
                if held.is_some() {
                    units.pop();
                }
                out.extend(
                    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
                );
                if let Some(unit) = held {
                    let bytes = if self.encoding == Encoding::Utf16Le {
                        unit.to_le_bytes()
                    } else {
                        unit.to_be_bytes()
                    };
                    self.carry.extend_from_slice(&bytes);
                }
                self.carry.extend_from_slice(&odd);
            }
        }
        out
    }

    /// What is left at the end of the file: an incomplete character.
    fn finish(&mut self) -> String {
        if self.carry.is_empty() {
            String::new()
        } else {
            self.carry.clear();
            char::REPLACEMENT_CHARACTER.to_string()
        }
    }
}

/// How much of a cut line each window repeats from the one before.
fn overlap(window: usize) -> usize {
    (window / 2).min(8192)
}

/// Assembles decoded text into numbered lines for the scanner, cutting a line longer than the
/// window into overlapping windows.
struct Lines {
    pending: String,
    number: usize,
    window: usize,
}

impl Lines {
    fn push(&mut self, text: &str, scanner: &mut Scanner) {
        for piece in text.split_inclusive('\n') {
            if let Some(end) = piece.strip_suffix('\n') {
                self.pending.push_str(end);
                let line = self.pending.strip_suffix('\r').unwrap_or(&self.pending);
                scanner.line(self.number, line);
                self.pending.clear();
                self.number = self.number.saturating_add(1);
                continue;
            }
            self.pending.push_str(piece);
            if self.pending.len() > self.window {
                scanner.line(self.number, &self.pending);
                let mut cut = self.pending.len().saturating_sub(overlap(self.window));
                while !self.pending.is_char_boundary(cut) {
                    cut = cut.saturating_add(1);
                }
                self.pending = self.pending.get(cut..).unwrap_or_default().to_owned();
            }
        }
    }

    fn finish(&mut self, scanner: &mut Scanner) {
        if !self.pending.is_empty() {
            scanner.line(self.number, &self.pending);
            self.pending.clear();
        }
    }
}

/// Every secret in a file's bytes, read `chunk` bytes at a time, with lines scanned in windows
/// of at most `window` bytes. Returns the findings and the encoding the file was read in.
pub fn scan_reader(
    reader: &mut dyn Read,
    chunk: usize,
    window: usize,
) -> std::io::Result<(Vec<Finding>, Encoding)> {
    let mut scanner = Scanner::default();
    let mut lines = Lines {
        pending: String::new(),
        number: 1,
        window,
    };
    let mut buffer = vec![0_u8; chunk.max(1)];
    // The first bytes are held until there are enough to tell the encoding.
    let mut head: Vec<u8> = Vec::new();
    let mut decoder: Option<Decoder> = None;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let data = buffer.get(..read).unwrap_or_default();
        if let Some(decoder) = decoder.as_mut() {
            lines.push(&decoder.decode(data), &mut scanner);
            continue;
        }
        head.extend_from_slice(data);
        if head.len() >= SNIFF_BYTES {
            let (started, text) = start(&head);
            lines.push(&text, &mut scanner);
            decoder = Some(started);
            head.clear();
        }
    }
    let mut decoder = match decoder {
        Some(decoder) => decoder,
        None => {
            let (decoder, text) = start(&head);
            lines.push(&text, &mut scanner);
            decoder
        }
    };
    lines.push(&decoder.finish(), &mut scanner);
    lines.finish(&mut scanner);
    Ok((scanner.finish(), decoder.encoding))
}

/// A decoder for a file that starts with `head`, and the text of `head`.
fn start(head: &[u8]) -> (Decoder, String) {
    let (encoding, mark) = detect(head);
    let mut decoder = Decoder {
        encoding,
        carry: Vec::new(),
    };
    let text = decoder.decode(head.get(mark..).unwrap_or_default());
    (decoder, text)
}

/// The lines one commit added to one file: commit, path, and the lines with their numbers.
pub type Added = (String, String, Vec<(usize, String)>);

/// Undoes Git's quoting of a path: `"…"` with C escapes, which Git uses for a path holding `"`,
/// `\` or a control character even with `core.quotePath=false`.
pub fn unquote(text: &str) -> Option<String> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    let mut bytes = Vec::new();
    let mut rest = inner.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let escaped = rest.next()?;
        let value = match escaped {
            b'a' => 0x07,
            b'b' => 0x08,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 0x0B,
            b'f' => 0x0C,
            b'r' => b'\r',
            b'"' | b'\\' => escaped,
            b'0'..=b'3' => {
                let mut value = u32::from(escaped.checked_sub(b'0')?);
                for _ in 0..2 {
                    let digit = rest.next()?;
                    if !(b'0'..=b'7').contains(&digit) {
                        return None;
                    }
                    value = value
                        .checked_mul(8)?
                        .checked_add(u32::from(digit.checked_sub(b'0')?))?;
                }
                u8::try_from(value).ok()?
            }
            _ => return None,
        };
        bytes.push(value);
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The path of a `+++ ` line of a patch, or `None` for `/dev/null`.
fn new_path(name: &str) -> Option<String> {
    let name = name.trim_end_matches(['\t', '\r']);
    let name = if name.starts_with('"') {
        unquote(name)?
    } else {
        name.to_owned()
    };
    name.strip_prefix("b/").map(str::to_owned)
}

/// The lines each commit added, by commit and path, from the output of `git log` with
/// [`LOG_ARGS`]. An added line that holds NUL bytes is given a second time without them, which
/// reads text that a UTF-16 file added.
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
        } else if in_header && let Some(name) = line.strip_prefix("+++ ") {
            path = new_path(name);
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
                if added.contains('\0') {
                    lines.push((next_line, added.replace('\0', "")));
                }
            }
            next_line = next_line.saturating_add(1);
        }
    }
    out
}

/// The options of `git log` the history scan reads: one patch per commit with no context, merges
/// against their first parent, every file as text, and no conversion that could hide a line.
pub const LOG_ARGS: [&str; 13] = [
    "-c",
    "core.quotePath=false",
    "log",
    "--format=commit %H",
    "-p",
    "-U0",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
    "--text",
    "--diff-merges=first-parent",
    "--end-of-options",
];

/// The commits the history scan reads, as `git log` arguments, and how to describe them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub revisions: String,
    pub description: String,
}

/// The range for a revision given from outside (`--since` or [`SINCE_VARIABLE`]), resolved in
/// the repository at `dir`.
pub fn range_since(dir: &Path, since: &str) -> Result<Range, String> {
    let whole = |why: String| Range {
        revisions: String::from("HEAD"),
        description: format!("the whole history reachable from HEAD, because {why}"),
    };
    if !since.is_empty() && since.bytes().all(|byte| byte == b'0') {
        return Ok(whole(format!("{since} is the all-zero hash")));
    }
    let spec = format!("{since}^{{commit}}");
    let resolved = process::git_capture_in(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &spec,
        ],
    )?;
    if resolved.success {
        let hash = resolved.stdout.trim().to_owned();
        Ok(Range {
            revisions: format!("{hash}..HEAD"),
            description: format!("the commits after {since}"),
        })
    } else {
        Ok(whole(format!("{since} is not a commit this clone has")))
    }
}

/// The findings in the lines each commit of `range` added, and the number of commits read.
/// A finding with the path it belongs to (for the allow list) and where to show it.
pub type Located = (String, String, Finding);

pub fn scan_history(dir: &Path, range: &Range) -> Result<(Vec<Located>, usize), String> {
    let mut args: Vec<&str> = LOG_ARGS.to_vec();
    args.push(&range.revisions);
    let log = process::git_in(dir, &args)?;
    let commits: BTreeSet<&str> = log
        .lines()
        .filter_map(|line| line.strip_prefix("commit "))
        .collect();
    let mut findings = Vec::new();
    for (commit, path, lines) in &added_lines(&log) {
        let lines: Vec<(usize, &str)> = lines
            .iter()
            .map(|(number, line)| (*number, line.as_str()))
            .collect();
        let short = commit.get(..10).unwrap_or(commit);
        for finding in scan(&lines) {
            findings.push((path.clone(), format!("{short}:{path}"), finding));
        }
    }
    Ok((findings, commits.len()))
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
        let starting = if finding.preview.is_empty() {
            String::new()
        } else {
            format!(" starting {:?}", finding.preview)
        };
        problems.push(Problem::new(
            where_,
            finding.line,
            format!(
                "possible {}{starting} (fingerprint {})",
                finding.kind, finding.fingerprint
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

/// The range of commits to scan: from `--since`, else from [`SINCE_VARIABLE`], else since the
/// merge base with `origin/main`. `Err` holds why the history cannot be checked.
fn history_range(since: Option<&str>) -> Result<Result<Range, String>, String> {
    let from_variable = std::env::var(SINCE_VARIABLE)
        .ok()
        .filter(|value| !value.trim().is_empty());
    let given = since.map(str::to_owned).or(from_variable);
    let root = process::workspace_root()?;
    if let Some(since) = given {
        return range_since(&root, since.trim()).map(Ok);
    }
    Ok(process::merge_base().map(|base| Range {
        revisions: format!("{base}..HEAD"),
        description: String::from("the commits since the merge base with origin/main"),
    }))
}

pub fn run(since: Option<&str>) -> Result<Ran, String> {
    let mut findings: Vec<(String, String, Finding)> = Vec::new();
    let mut scanned = 0_usize;
    let mut decoded: Vec<String> = Vec::new();
    for path in repo::files()? {
        let absolute = repo::path(&path)?;
        let mut file = std::fs::File::open(&absolute)
            .map_err(|error| format!("cannot read {path}: {error}"))?;
        let (found, encoding) = scan_reader(&mut file, CHUNK_BYTES, WINDOW_BYTES)
            .map_err(|error| format!("cannot read {path}: {error}"))?;
        scanned = scanned.saturating_add(1);
        if encoding != Encoding::Utf8 {
            decoded.push(format!("{path} ({encoding:?})"));
        }
        for finding in found {
            findings.push((path.clone(), path.clone(), finding));
        }
    }
    let history = match history_range(since)? {
        Ok(range) => {
            let (found, commits) = scan_history(&process::workspace_root()?, &range)?;
            findings.extend(found);
            Ok((range, commits))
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
        "secrets: scanned {scanned} files, every one whatever its size and encoding{}",
        match &history {
            Ok((range, commits)) => format!(
                ", and the added lines of {commits} commit(s): {}",
                range.description
            ),
            Err(_) => String::new(),
        }
    );
    if !decoded.is_empty() {
        println!("secrets: read as UTF-16: {}", decoded.join(", "));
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
    use super::{
        Encoding, Kind, Range, added_lines, fingerprint, judge, parse_allow_list, range_since,
        scan, scan_history, scan_reader, unquote,
    };
    use crate::process;
    use firecraft_testkit::covers;
    use std::path::{Path, PathBuf};

    /// Builds a sample from pieces, so that the source holds no secret-shaped text.
    fn join(parts: &[&str]) -> String {
        parts.concat()
    }

    fn filler(length: usize) -> String {
        "aB3_x9-Qz".chars().cycle().take(length).collect()
    }

    fn api_key() -> String {
        join(&["AI", "za", &filler(35)])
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

    /// The kinds found in a file's bytes, read in chunks of `chunk` bytes.
    fn file_kinds(bytes: &[u8], chunk: usize, window: usize) -> (Vec<(usize, Kind)>, Encoding) {
        let (found, encoding) = scan_reader(&mut &bytes[..], chunk, window).unwrap();
        (
            found
                .into_iter()
                .map(|finding| (finding.line, finding.kind))
                .collect(),
            encoding,
        )
    }

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|unit| {
                if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                }
            })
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
    fn finds_the_forms_the_review_found_missing() {
        covers!("SEC-086");
        let alnum: String = "Ab3xQ9".chars().cycle().take(36).collect();
        let token = filler(32);
        let text = [
            join(&["refresh ", "gh", "r_", &alnum]),
            join(&["Authorization: ", "Bearer\t", &token]),
            join(&["Authorization:"]),
            join(&["  ", "Bearer ", &token]),
            join(&["\"authorization\": \"", "Bearer"]),
            join(&["    ", &token, "\""]),
            join(&["-----BEGIN ", "PGP PRIVATE", " KEY BLOCK-----"]),
            join(&["-----BEGIN ", "OPENSSH"]),
            join(&["PRIVATE", " KEY-----"]),
            join(&["tls.key: ", "LS0tLS1", "CRUdJTi", "BQUklWQVRFIEtFWS0tLS0t"]),
            join(&["refresh_token=", "1%2", "F%2F", "0g", &filler(60)]),
        ]
        .join("\n");
        assert_eq!(
            kinds(&text),
            [
                (1, Kind::GitHubToken),
                (2, Kind::BearerToken),
                (4, Kind::BearerToken),
                (5, Kind::BearerToken),
                (7, Kind::PrivateKey),
                (8, Kind::PrivateKey),
                (10, Kind::EncodedPrivateKey),
                (11, Kind::RefreshToken),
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
            String::from("The header is Authorization: Bearer <token>."),
            String::from("a bearer token"),
        ]
        .join("\n");
        assert_eq!(kinds(&text), []);
    }

    #[test]
    fn findings_show_at_most_the_fixed_prefix() {
        covers!("SEC-086");
        let secret = api_key();
        let found = scan(&[(7, secret.as_str())]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].preview, "AIza");
        let problems = judge(&[("a.rs".into(), "a.rs".into(), found[0].clone())], &[]);
        let message = problems[0].to_string();
        assert!(message.starts_with("a.rs:7: possible Google API key starting \"AIza\""));
        assert!(!message.contains(&filler(35)));
        // A bearer token has no fixed prefix, so nothing of it is shown.
        let token = filler(32);
        let line = join(&["Authorization: Bearer ", &token]);
        let found = scan(&[(3, line.as_str())]);
        let message =
            judge(&[("b.rs".into(), "b.rs".into(), found[0].clone())], &[])[0].to_string();
        assert!(
            message.starts_with(
                "b.rs:3: possible bearer token in an Authorization header (fingerprint "
            ),
            "{message}"
        );
        for window in token.as_bytes().windows(4) {
            let piece = std::str::from_utf8(window).unwrap();
            assert!(!message.contains(piece), "{message}");
        }
    }

    #[test]
    fn reads_every_file_whatever_its_bytes() {
        covers!("SEC-086");
        let line = join(&["key = ", &api_key(), "\n"]);
        let expected = vec![(2, Kind::GoogleApiKey)];
        // One NUL byte, one Latin-1 byte, a UTF-8 byte-order mark.
        let mut nul = b"a\0b\n".to_vec();
        nul.extend_from_slice(line.as_bytes());
        let mut latin1 = b"caf\xe9\n".to_vec();
        latin1.extend_from_slice(line.as_bytes());
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(format!("x\n{line}").as_bytes());
        for bytes in [&nul, &latin1, &bom] {
            assert_eq!(
                file_kinds(bytes, 4096, 4096),
                (expected.clone(), Encoding::Utf8)
            );
        }
        // UTF-16, as Windows PowerShell 5 writes it, with and without a byte-order mark.
        let text = format!("first line of the file\n{line}");
        let mut le = vec![0xFF, 0xFE];
        le.extend(utf16(&text, true));
        let mut be = vec![0xFE, 0xFF];
        be.extend(utf16(&text, false));
        assert_eq!(
            file_kinds(&le, 4096, 4096),
            (expected.clone(), Encoding::Utf16Le)
        );
        assert_eq!(
            file_kinds(&be, 4096, 4096),
            (expected.clone(), Encoding::Utf16Be)
        );
        assert_eq!(
            file_kinds(&utf16(&text, true), 4096, 4096),
            (expected.clone(), Encoding::Utf16Le)
        );
        assert_eq!(
            file_kinds(&utf16(&text, false), 4096, 4096),
            (expected.clone(), Encoding::Utf16Be)
        );
        // Read in chunks of a few bytes, UTF-16 characters and surrogate pairs are cut too.
        let mut emoji = vec![0xFF, 0xFE];
        emoji.extend(utf16(&format!("\u{1F600}\u{1F600} x\n{line}"), true));
        for chunk in 1..8 {
            assert_eq!(file_kinds(&emoji, chunk, 4096).0, expected, "chunk {chunk}");
            assert_eq!(file_kinds(&le, chunk, 4096).0, expected, "chunk {chunk}");
        }
    }

    #[test]
    fn a_large_file_is_scanned_to_the_end_across_chunk_boundaries() {
        covers!("SEC-086");
        // The reviewer's probe in small: a key on the last line of a file far larger than one
        // chunk, then a key inside a line far longer than the window.
        let mut text = "padding line\n".repeat(500);
        text.push_str(&join(&["x ", &api_key(), "\n"]));
        let long_line = format!("{}{} {}\n", "y".repeat(300), "", api_key());
        let long_line = format!("{} {}", long_line.trim_end(), "z".repeat(300));
        text.push_str(&long_line);
        for chunk in [7, 13, 64, 4096] {
            let (found, _) = file_kinds(text.as_bytes(), chunk, 128);
            let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
            let mut unique = lines.clone();
            unique.dedup();
            assert_eq!(unique, [501, 502], "chunk {chunk}: {found:?}");
        }
        // A key cut by every possible chunk boundary.
        let small = join(&[&"a".repeat(100), "\n", &api_key(), "\nb\n"]);
        for chunk in 1..small.len() {
            assert_eq!(
                file_kinds(small.as_bytes(), chunk, 4096).0,
                [(2, Kind::GoogleApiKey)],
                "chunk {chunk}"
            );
        }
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
                   +only\n\
                   diff --git \"a/q\\\"t\\tz\\303\\251.txt\" \"b/q\\\"t\\tz\\303\\251.txt\"\n\
                   --- /dev/null\n\
                   +++ \"b/q\\\"t\\tz\\303\\251.txt\"\n\
                   @@ -0,0 +1 @@\n\
                   +u\0t\0f\0\n";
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
                (
                    "def".to_owned(),
                    "q\"t\tzé.txt".to_owned(),
                    vec![(1, "u\0t\0f\0".to_owned()), (1, "utf".to_owned())]
                ),
            ]
        );
        assert_eq!(unquote("\"a\\\\b\"").as_deref(), Some("a\\b"));
        assert_eq!(unquote("\"a\\q\""), None);
        assert_eq!(unquote("plain"), None);
    }

    /// A Git repository of its own under the system's temporary directory, removed when dropped.
    struct Repository(PathBuf);

    impl Repository {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("xtask-secrets-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let repository = Self(dir);
            repository.git(&["init", "--quiet", "--initial-branch=main"]);
            repository
        }

        /// Runs git with an identity and settings of its own, whatever the user's configuration.
        fn git(&self, args: &[&str]) -> String {
            let mut all = vec![
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=.no-hooks",
                "-c",
                "core.autocrlf=false",
            ];
            all.extend_from_slice(args);
            process::git_in(&self.0, &all).unwrap()
        }

        fn commit_file(&self, path: &str, text: &str, message: &str) {
            std::fs::write(self.0.join(path), text).unwrap();
            self.git(&["add", "--", path]);
            self.git(&["commit", "--quiet", "-m", message]);
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn history_paths(repository: &Repository, range: &Range) -> Vec<String> {
        let (found, _) = scan_history(repository.path(), range).unwrap();
        let mut paths: Vec<String> = found.into_iter().map(|(path, _, _)| path).collect();
        paths.sort();
        paths.dedup();
        paths
    }

    #[test]
    fn the_history_scan_reads_merges_quoted_paths_and_a_range_from_outside() {
        covers!("SEC-086");
        let repository = Repository::new("history");
        let secret = join(&["key = ", &api_key(), "\n"]);
        repository.commit_file("base.txt", "base\n", "base");
        let base = repository.git(&["rev-parse", "HEAD"]).trim().to_owned();
        repository.git(&["checkout", "--quiet", "-b", "topic"]);
        repository.commit_file("topic.txt", "topic\n", "topic");
        repository.git(&["checkout", "--quiet", "main"]);
        repository.commit_file("main.txt", "main\n", "main");
        // A file added while resolving the merge appears only in the merge commit.
        repository.git(&["merge", "--quiet", "--no-ff", "--no-commit", "topic"]);
        std::fs::write(repository.path().join("merge.txt"), &secret).unwrap();
        repository.git(&["add", "--", "merge.txt"]);
        repository.git(&["commit", "--quiet", "-m", "merge"]);
        // A path Git quotes, which a file system may refuse, so it is written to the index only.
        let blob = {
            let file = repository.path().join("blob.tmp");
            std::fs::write(&file, &secret).unwrap();
            let hash = repository.git(&["hash-object", "-w", "blob.tmp"]);
            std::fs::remove_file(file).unwrap();
            hash.trim().to_owned()
        };
        let info = format!("100644,{blob},quo\"ted\tname.txt");
        repository.git(&[
            "-c",
            "core.protectNTFS=false",
            "update-index",
            "--add",
            "--cacheinfo",
            &info,
        ]);
        repository.git(&["commit", "--quiet", "-m", "quoted"]);
        // A UTF-16 file, which Git calls binary.
        let mut wide = vec![0xFF, 0xFE];
        wide.extend(utf16(&secret, true));
        std::fs::write(repository.path().join("wide.txt"), wide).unwrap();
        repository.git(&["add", "--", "wide.txt"]);
        repository.git(&["commit", "--quiet", "-m", "wide"]);

        let expected = ["merge.txt", "quo\"ted\tname.txt", "wide.txt"];
        let after_base = range_since(repository.path(), &base).unwrap();
        assert_eq!(after_base.revisions, format!("{base}..HEAD"));
        assert_eq!(history_paths(&repository, &after_base), expected);
        for (since, why) in [
            (
                "0000000000000000000000000000000000000000",
                "is the all-zero hash",
            ),
            ("not-a-revision", "is not a commit this clone has"),
        ] {
            let range = range_since(repository.path(), since).unwrap();
            assert_eq!(range.revisions, "HEAD");
            assert!(
                range
                    .description
                    .starts_with("the whole history reachable from HEAD")
                    && range.description.ends_with(why),
                "{}",
                range.description
            );
            assert_eq!(history_paths(&repository, &range), expected);
        }
        let head = repository.git(&["rev-parse", "HEAD"]);
        assert_eq!(
            history_paths(
                &repository,
                &range_since(repository.path(), head.trim()).unwrap()
            ),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_allow_list_needs_a_path_a_fingerprint_and_a_reason() {
        covers!("SEC-086");
        let secret = api_key();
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
