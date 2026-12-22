//! Property tests (Verify code P): the shared configuration, and generators of hostile input that
//! more than one crate's properties feed to the code under test (ARC-004).
//!
//! # How a property test is written
//!
//! A property test is a `#[test]` inside `proptest! { … }`, in a `properties` module next to the
//! code it exercises, and it starts with its marker like any other test:
//!
//! ```
//! use firecraft_testkit::covers;
//! use firecraft_testkit::property::{config, hostile_text};
//! use firecraft_testkit::property::proptest::prelude::*;
//!
//! proptest! {
//!     #![proptest_config(config(64))]
//!
//!     // In a test module, `#[test]` goes here; this example calls the function from `main`.
//!     fn reversing_twice_is_the_identity(text in hostile_text(40)) {
//!         covers!(P: "ARC-004");
//!         let twice: String = text.chars().rev().collect::<String>().chars().rev().collect();
//!         prop_assert_eq!(twice, text);
//!     }
//! }
//! # fn main() {
//! #     reversing_twice_is_the_identity();
//! # }
//! ```
//!
//! It asserts at least that the code returns rather than panics on whatever it is given, and
//! wherever the code has a stronger rule (a host outside the allow list is never admitted, an
//! escaped line holds no control character), that rule.
//!
//! # Deterministic runs
//!
//! [`config`] is the only configuration a property test uses. It fixes three things, so that the
//! same commit runs the same cases on every machine and every run:
//!
//! - the generator and its seed ([`SEED`], ChaCha), instead of a seed from the operating system;
//! - no failure persistence: proptest writes no `proptest-regressions` files into the source
//!   tree, and reads none;
//! - a bound on shrinking, in steps ([`MAX_SHRINK_ITERS`]) and in time ([`MAX_SHRINK_TIME_MS`]),
//!   so that a failure is reduced to a minimal input and printed well before nextest ends a test
//!   that runs too long (`.config/nextest.toml`: four periods of 60 seconds). A property whose
//!   cases are slow may print an input that is smaller than the first failure but not minimal.
//!
//! A failing property prints the minimal input it found. A defect found that way is fixed together
//! with a unit test that pins that input (QA-043), so a regression stays caught even after a
//! change to a generator changes the cases the fixed seed produces. A rule the code cannot meet
//! yet is reported, and its property stays visible as a failing or `#[ignore]`d test that says
//! why, never silently weakened.
//!
//! [`config`] itself reads no environment variable. The `proptest!` macro still applies proptest's
//! `PROPTEST_*` environment variables on top of the configuration it is given, which is how a
//! developer runs more cases or another seed locally with `cargo nextest run` or `cargo test`
//! (`PROPTEST_CASES=100000`, `PROPTEST_RNG_SEED=7`). `cargo xtask` removes them from every program
//! it starts, so the gate always runs the cases of this configuration.
//!
//! # Speed
//!
//! The properties run in `cargo xtask ci` on three operating systems on every push, so each
//! chooses its case count for a whole set that takes seconds: a few hundred to a few thousand
//! cases for pure functions, a few dozen where a case touches the disk.

pub use proptest;

use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, RngSeed};
use serde_json::{Map, Number, Value};

/// The seed of every property test.
pub const SEED: u64 = 0x00A4_C004;

/// The most shrinking steps a failure takes before it is reported.
pub const MAX_SHRINK_ITERS: u32 = 20_000;

/// The longest a failure shrinks, in milliseconds, before it is reported with the smallest input
/// found so far: 30 seconds, well under the four minutes after which nextest ends a test of the
/// `ci` profile, so that a failure always prints its input.
pub const MAX_SHRINK_TIME_MS: u32 = 30_000;

/// The configuration of a property test that runs `cases` cases, as the module documentation
/// describes.
///
/// Every field is written here, with no `..Config::default()`: proptest's default reads the
/// `PROPTEST_*` environment variables, so taking any field from it would let the environment
/// change what this returns (QA-074). A field a new proptest version adds fails to compile here
/// until it is chosen. The other values are proptest's own defaults.
#[must_use]
pub fn config(cases: u32) -> Config {
    Config {
        cases,
        max_local_rejects: 65_536,
        max_global_rejects: 1024,
        max_flat_map_regens: 1_000_000,
        failure_persistence: None,
        source_file: None,
        test_name: None,
        max_shrink_time: MAX_SHRINK_TIME_MS,
        max_shrink_iters: MAX_SHRINK_ITERS,
        max_default_size_range: 100,
        result_cache: proptest::test_runner::noop_result_cache,
        verbose: 0,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(SEED),
        // The toolkit's own test support, which `gui` turns on, builds proptest with these two.
        #[cfg(feature = "gui")]
        fork: false,
        #[cfg(feature = "gui")]
        timeout: 0,
        _non_exhaustive: (),
    }
}

/// `count` values of `strategy`, drawn with the configuration of [`config`]: the same values on
/// every run. For the plain tests that show a generator reaches every outcome (see
/// `CONTRIBUTING.md`), which count what the drawn values lead to.
///
/// # Panics
///
/// When the strategy cannot produce a value (a filter that rejects everything).
#[must_use]
#[expect(
    clippy::panic,
    reason = "a strategy that draws nothing is a broken test, reported the way a test fails"
)]
pub fn draw<S: Strategy>(strategy: &S, count: usize) -> Vec<S::Value> {
    let mut runner = proptest::test_runner::TestRunner::new(config(1));
    (0..count)
        .map(|_| {
            strategy
                .new_tree(&mut runner)
                .map(|tree| proptest::strategy::ValueTree::current(&tree))
                .unwrap_or_else(|reason| panic!("the strategy produced no value: {reason}"))
        })
        .collect()
}

/// Characters that break naive text handling, mixed with any character at all:
///
/// - the C0 and C1 controls and DEL, which drive terminals and end lines;
/// - format characters (Cf): the bidirectional controls, the zero-width characters, the soft
///   hyphen, the byte-order mark and the tag characters, which reorder or hide text;
/// - the line and paragraph separators;
/// - the characters next to the surrogate range and at the ends of the planes, which a char cannot
///   hold but which code converting from UTF-16 meets (`U+D7FF`, `U+E000`, `U+FFFD`, `U+FFFE`,
///   `U+FFFF`, `U+10FFFF`);
/// - combining marks, right-to-left letters, full-width forms and look-alike letters, which
///   change how a name is read or normalized;
/// - the ASCII characters that delimit things: braces, quotes, slashes, `%`, `@`, `:`, `.`, `#`.
pub fn hostile_char() -> impl Strategy<Value = char> {
    prop_oneof![
        3 => any::<char>(),
        2 => prop::char::range('\u{0}', '\u{1f}'),
        1 => prop::char::range('\u{7f}', '\u{9f}'),
        2 => prop::sample::select(FORMAT_AND_EDGE_CHARACTERS),
        3 => prop::sample::select(DELIMITERS),
        3 => prop::char::range('a', 'z'),
    ]
}

/// Text of up to `max_chars` characters of [`hostile_char`].
pub fn hostile_text(max_chars: usize) -> impl Strategy<Value = String> {
    prop::collection::vec(hostile_char(), 0..=max_chars)
        .prop_map(|chars| chars.into_iter().collect())
}

/// Format characters, separators, and the characters at the edges of the surrogate range and the
/// planes.
pub const FORMAT_AND_EDGE_CHARACTERS: &[char] = &[
    '\u{AD}',
    '\u{600}',
    '\u{61C}',
    '\u{6DD}',
    '\u{70F}',
    '\u{180E}',
    '\u{200B}',
    '\u{200C}',
    '\u{200D}',
    '\u{200E}',
    '\u{200F}',
    '\u{202A}',
    '\u{202B}',
    '\u{202C}',
    '\u{202D}',
    '\u{202E}',
    '\u{2028}',
    '\u{2029}',
    '\u{2060}',
    '\u{2064}',
    '\u{2066}',
    '\u{2067}',
    '\u{2068}',
    '\u{2069}',
    '\u{206F}',
    '\u{FEFF}',
    '\u{FFF9}',
    '\u{FFFB}',
    '\u{110BD}',
    '\u{1D173}',
    '\u{E0001}',
    '\u{E0041}',
    '\u{E007F}',
    '\u{D7FF}',
    '\u{E000}',
    '\u{FFFD}',
    '\u{FFFE}',
    '\u{FFFF}',
    '\u{10FFFF}',
    '\u{301}',
    '\u{5D0}',
    '\u{627}',
    '\u{FF0E}',
    '\u{3002}',
    '\u{FF21}',
    '\u{430}',
    '\u{131}',
    '\u{17F}',
    '\u{212A}',
    '\u{1E9E}',
    '\u{FB01}',
];

/// The ASCII characters that delimit parts of URLs, paths, JSON, patterns and command lines.
pub const DELIMITERS: &[char] = &[
    '{', '}', '[', ']', '"', '\'', '\\', '/', '%', '@', ':', '.', '#', '?', '&', '=', '-', '_',
    '+', ' ', ',', '*', '0', '9', 'A', 'Z',
];

/// Any JSON value, nested up to `depth` levels: every kind of number (the extremes of `i64` and
/// `u64`, floats from the smallest subnormal to the largest finite, negative zero), strings of
/// [`hostile_text`], and objects whose keys are names a parameter type might declare as well as
/// hostile text.
pub fn json_value(depth: u32) -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        json_number().prop_map(Value::Number),
        hostile_text(12).prop_map(Value::String),
        prop::sample::select(KEYS).prop_map(|key| Value::String(String::from(key))),
    ];
    leaf.prop_recursive(depth, 96, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::vec((json_key(), inner), 0..6)
                .prop_map(|entries| Value::Object(entries.into_iter().collect::<Map<_, _>>())),
        ]
    })
}

/// A JSON number of any kind.
pub fn json_number() -> impl Strategy<Value = Number> {
    prop_oneof![
        any::<i64>().prop_map(Number::from),
        any::<u64>().prop_map(Number::from),
        prop::sample::select(EDGE_INTEGERS).prop_map(Number::from),
        any::<f64>().prop_filter_map("finite", Number::from_f64),
        prop::sample::select(EDGE_FLOATS).prop_filter_map("finite", Number::from_f64),
    ]
}

/// Integers at the edges of the integer types.
const EDGE_INTEGERS: &[i64] = &[
    0,
    1,
    -1,
    255,
    256,
    -129,
    65_535,
    65_536,
    2_147_483_647,
    2_147_483_648,
    -2_147_483_649,
    4_294_967_295,
    4_294_967_296,
    i64::MAX,
    i64::MIN,
];

/// Floats at the edges of `f32` and `f64`.
const EDGE_FLOATS: &[f64] = &[
    0.0,
    -0.0,
    0.5,
    1.0e308,
    -1.0e308,
    f64::MAX,
    f64::MIN,
    f64::MIN_POSITIVE,
    5.0e-324,
    3.402_823_466_385_288_6e38,
    3.402_823_5e38,
    -3.402_823_5e38,
    1.0e39,
    1.0e-46,
    9_007_199_254_740_993.0,
    18_446_744_073_709_551_616.0,
];

/// Object keys: names a parameter type might declare, numbers in every spelling a map key may
/// have, and hostile text.
pub fn json_key() -> impl Strategy<Value = String> {
    prop_oneof![
        2 => prop::sample::select(KEYS).prop_map(String::from),
        1 => hostile_text(8),
    ]
}

/// Keys that hit declared fields, variants, flags and every spelling of an integer key.
pub const KEYS: &[&str] = &[
    "collection",
    "limit",
    "filters",
    "labels",
    "order",
    "field",
    "op",
    "value",
    "equal",
    "between",
    "low",
    "high",
    "ascending",
    "Alpha",
    "Beta",
    "Unit",
    "Size",
    "true",
    "false",
    "0",
    "1",
    "-1",
    "+1",
    "-0",
    "01",
    "00",
    "1.0",
    "1e2",
    " 1",
    "255",
    "256",
    "-129",
    "4294967296",
    "18446744073709551616",
    "340282366920938463463374607431768211455",
    "340282366920938463463374607431768211456",
    "-170141183460469231731687303715884105729",
    "",
];

/// The hosts of the egress allow list and its loopback spellings, the hosts next to them, and
/// spellings of `127.0.0.1` and `::1`.
pub const HOSTS: &[&str] = &[
    "oauth2.googleapis.com",
    "firebase.googleapis.com",
    "firestore.googleapis.com",
    "identitytoolkit.googleapis.com",
    "firebasedatabase.googleapis.com",
    "storage.googleapis.com",
    "firebasestorage.googleapis.com",
    "demo-db.firebaseio.com",
    "a.b.firebaseio.com",
    "demo-db.europe-west1.firebasedatabase.app",
    "firebaseio.com",
    "firebasedatabase.app",
    "googleapis.com",
    "www.googleapis.com",
    "api.github.com",
    "evil.example",
    "localhost",
    "localhost.",
    "127.0.0.1",
    "127.1",
    "127.0.0.2",
    "0x7f.0.0.1",
    "0177.0.0.1",
    "2130706433",
    "0.0.0.0",
    "[::1]",
    "[0:0:0:0:0:0:0:1]",
    "[::ffff:127.0.0.1]",
    "[::]",
    "xn--fiq228c.firebaseio.com",
    "-x.firebaseio.com",
    "x-.firebaseio.com",
    "a_b.firebaseio.com",
];

/// Text that is, or is close to, a URL the egress policy must judge. Half the cases are a URL of
/// one of [`HOSTS`] with one twist (the scheme's case, user information, a respelled host, a port,
/// a path that names another host), so that both admission and every refusal are reached; the
/// others combine every twist at once (a scheme in any case or none, user information, a host
/// spelled with upper case, a trailing dot, percent-encoding, full-width letters and dots,
/// characters that IDNA maps to nothing, look-alike letters, another label before or after it, a
/// port in any spelling, a path, query or fragment that holds another host, stray characters), or
/// are hostile text alone.
pub fn url_text() -> impl Strategy<Value = String> {
    let parts = || {
        (
            prop::sample::select(SCHEMES),
            prop::sample::select(SEPARATORS),
            prop::sample::select(USERINFO),
            host_spelling(),
            prop::sample::select(PORTS),
            prop::sample::select(TAILS),
        )
    };
    let one_twist = (
        prop::sample::select(&["https", "http"][..]),
        prop::sample::select(HOSTS),
        prop::sample::select(&["", "/", "/v1/x?alt=json", "#top"][..]),
        0_u8..7,
        parts(),
        prop::sample::select(&[":", ":443", ":0443", ":80", ":8080", ":65536", ":x"][..]),
    )
        .prop_map(|(scheme, host, tail, twist, parts, port)| {
            let (any_scheme, separator, userinfo, respelled, _, any_tail) = parts;
            match twist {
                0 => format!("{scheme}://{host}{tail}"),
                1 => format!("{any_scheme}://{host}{tail}"),
                2 => format!("{scheme}{separator}{host}{tail}"),
                3 => format!("{scheme}://{userinfo}{host}{tail}"),
                4 => format!("{scheme}://{respelled}{tail}"),
                5 => format!("https://{host}{port}{tail}"),
                _ => format!("{scheme}://{host}{any_tail}"),
            }
        });
    let every_twist = (
        parts(),
        prop_oneof![
            4 => Just(String::new()),
            1 => prop::collection::vec(
                prop_oneof![prop::sample::select(DELIMITERS), prop::char::range('a', 'z')],
                1..6,
            )
            .prop_map(|chars| chars.into_iter().collect::<String>()),
            1 => hostile_text(6),
        ],
    )
        .prop_map(|((scheme, separator, userinfo, host, port, tail), noise)| {
            format!("{scheme}{separator}{userinfo}{host}{port}{tail}{noise}")
        });
    prop_oneof![5 => one_twist, 4 => every_twist, 1 => hostile_text(40)]
}

/// One of [`HOSTS`], respelled.
pub fn host_spelling() -> impl Strategy<Value = String> {
    (
        prop::sample::select(HOSTS),
        prop_oneof![
            2 => Just(Vec::new()),
            1 => prop::collection::vec((any::<prop::sample::Index>(), 0_u8..9), 1..3),
        ],
        prop::sample::select(HOST_AFFIXES),
        prop::sample::select(HOST_AFFIXES),
    )
        .prop_map(|(host, edits, before, after)| {
            let mut chars: Vec<String> = host.chars().map(String::from).collect();
            for (index, edit) in edits {
                if chars.is_empty() {
                    break;
                }
                let at = index.index(chars.len());
                let Some(slot) = chars.get_mut(at) else {
                    continue;
                };
                *slot = respell(slot, edit);
            }
            format!("{before}{}{after}", chars.concat())
        })
}

/// One character of a host, respelled by edit `edit`.
fn respell(text: &str, edit: u8) -> String {
    let Some(c) = text.chars().next() else {
        return String::from(text);
    };
    match edit {
        0 => c.to_uppercase().collect(),
        1 => format!("%{:02X}", u32::from(c) & 0xFF),
        2 if c == '.' => String::from("\u{FF0E}"),
        2 => full_width(c).map_or_else(|| String::from(text), String::from),
        3 => format!("{c}\u{AD}"),
        4 => format!("{c}\u{200B}"),
        5 if c == 'a' => String::from("\u{430}"),
        5 if c == 'o' => String::from("\u{43E}"),
        5 => format!("{c}\u{301}"),
        6 => String::new(),
        7 => format!("{c}{c}"),
        _ if c == '.' => String::from("\u{3002}"),
        _ => format!("{c}."),
    }
}

/// The full-width form of an ASCII letter or digit.
fn full_width(c: char) -> Option<char> {
    if c.is_ascii_alphanumeric() {
        char::from_u32(u32::from(c).checked_add(0xFEE0)?)
    } else {
        None
    }
}

const SCHEMES: &[&str] = &[
    "https",
    "https",
    "https",
    "https",
    "https",
    "https",
    "http",
    "http",
    "http",
    "http",
    "HTTPS",
    "HtTpS",
    "Http",
    "ftp",
    "ws",
    "file",
    "javascript",
    "data",
    "",
    "https+unix",
];

const SEPARATORS: &[&str] = &[
    "://", "://", "://", "://", "://", "://", "://", "://", ":/", ":", ":///", ":\\\\", "://\\",
    "//",
];

const USERINFO: &[&str] = &[
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "user@",
    "user:secret@",
    ":@",
    "@",
    "%40@",
    "firestore.googleapis.com@",
    "a@b@",
    "localhost:80@",
];

const HOST_AFFIXES: &[&str] = &[
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "",
    "evil.",
    "x.",
    ".",
    ".evil.example",
    ".",
    "..",
    "%2e",
    "\u{FF0E}",
];

const PORTS: &[&str] = &[
    "", "", "", "", "", "", "", "", ":", ":443", ":80", ":0443", ":8080", ":9099", ":65535",
    ":65536", ":-1", ":x", ":4.4",
];

const TAILS: &[&str] = &[
    "",
    "/",
    "/v1/projects/p/databases/(default)/documents",
    "?alt=json",
    "#top",
    "/@evil.example",
    "#@evil.example",
    "?@evil.example/",
    "/..%2f..%2f",
    "/%2e%2e/",
    "/./../",
    "?next=https://evil.example/",
    "//evil.example/",
    "\\evil.example",
];

#[cfg(test)]
mod tests {
    use proptest::strategy::{Strategy, ValueTree};
    use proptest::test_runner::TestRunner;

    use super::{MAX_SHRINK_TIME_MS, config, draw, hostile_text, json_value, url_text};
    use crate::covers;

    /// The same configuration gives the same cases, run after run: the seed is fixed.
    #[test]
    fn the_configuration_generates_the_same_cases_every_time() {
        covers!("QA-030", "QA-074");
        let draws = || {
            let mut runner = TestRunner::new(config(1));
            (0..20)
                .map(|_| {
                    let text = hostile_text(20).new_tree(&mut runner).unwrap().current();
                    let url = url_text().new_tree(&mut runner).unwrap().current();
                    let json = json_value(4).new_tree(&mut runner).unwrap().current();
                    (text, url, json)
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(draws(), draws());
        let config = config(7);
        assert_eq!(config.cases, 7);
        assert!(config.failure_persistence.is_none());
        assert_eq!(draw(&hostile_text(20), 20), draw(&hostile_text(20), 20));
    }

    /// Shrinking is bounded in time, well under the time after which nextest ends a test of the
    /// `ci` profile (`slow-timeout = { period = "60s", terminate-after = 4 }`), so that a failure
    /// prints its input before the test is ended.
    #[test]
    fn shrinking_ends_well_before_nextest_ends_the_test() {
        covers!("QA-074");
        let config = config(1);
        assert_eq!(config.max_shrink_time, MAX_SHRINK_TIME_MS);
        assert!(config.max_shrink_time > 0, "0 means no bound");
        // Four periods of 60 seconds.
        let nextest_ends_after_ms: u32 = 240_000;
        assert!(MAX_SHRINK_TIME_MS.checked_mul(4) <= Some(nextest_ends_after_ms));
        assert!(config.max_shrink_iters > 0);
    }
}
