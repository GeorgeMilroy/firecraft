//! The one error type of section 9 of the architecture spec (`docs/specs/002-architecture.md`).
//!
//! An [`Error`] carries a [`Category`] from the table of that section, a stable machine-readable
//! [`ErrorCode`], and a list of [`Fact`]s for diagnostics. It deliberately carries no sentence: the
//! `ui` layer turns the code and the facts into a translated message and a next step (ARC-050).
//!
//! The code, the fact names and textual fact values are [`StaticText`]: text written in the
//! source, which no value produced at run time can become (see [`crate::literal`]). So an error
//! can never carry a credential, a token, a header value, a document value or an identifier read
//! at run time (SEC-040, SEC-041). Callers that need to say *which* value was wrong use a static
//! name for it ("`field`": "`bucket_name`") and leave the value out.
//!
//! The one other kind of text a fact can hold is a [`DeclaredName`]: the name a Rust type declares
//! for one of its fields or variants, which the parameter deserializer of the engine reports as
//! the path to a value that does not fit. Its constructor is banned by the lint configuration
//! everywhere else, and it accepts only the shape of such a name.

use std::error::Error as StdError;
use std::fmt;

use crate::literal::{Escaped, Literal, StaticText};

/// The category of an error: what kind of failure it is, which decides whether it may be retried
/// automatically and what the user is told (the table of spec 002, section 9).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    /// Credential missing, expired or revoked.
    Auth,
    /// The credential lacks a permission.
    Permission,
    /// The resource does not exist (any more).
    NotFound,
    /// A precondition failed: the data changed since it was read.
    Conflict,
    /// Rate limit or quota exceeded.
    Quota,
    /// Offline, DNS, TLS, timeout.
    Network,
    /// A value breaks a documented limit or rule.
    InvalidInput,
    /// The platform, edition or emulator cannot do this.
    Unsupported,
    /// The user stopped it.
    Cancelled,
    /// A bug.
    Internal,
}

impl Category {
    /// Every category, in the order of the table.
    pub const ALL: [Self; 10] = [
        Self::Auth,
        Self::Permission,
        Self::NotFound,
        Self::Conflict,
        Self::Quota,
        Self::Network,
        Self::InvalidInput,
        Self::Unsupported,
        Self::Cancelled,
        Self::Internal,
    ];

    /// Whether, and how, a failure of this category may be retried automatically, as the column
    /// "Retried automatically" of the table states. The backoff itself is ARC-052 (M2).
    #[must_use]
    pub const fn retry(self) -> Retry {
        match self {
            Self::Auth => Retry::OnceAfterTokenRefresh,
            Self::Quota => Retry::WithBackoff,
            Self::Network => Retry::WithBackoffIfIdempotent,
            Self::Permission
            | Self::NotFound
            | Self::Conflict
            | Self::InvalidInput
            | Self::Unsupported
            | Self::Cancelled
            | Self::Internal => Retry::Never,
        }
    }

    /// The category's stable name in lower case, for logs and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.text().as_str()
    }

    /// The category's stable name as [`StaticText`], for a fact.
    #[must_use]
    pub const fn text(self) -> StaticText {
        match self {
            Self::Auth => crate::text!("auth"),
            Self::Permission => crate::text!("permission"),
            Self::NotFound => crate::text!("not_found"),
            Self::Conflict => crate::text!("conflict"),
            Self::Quota => crate::text!("quota"),
            Self::Network => crate::text!("network"),
            Self::InvalidInput => crate::text!("invalid_input"),
            Self::Unsupported => crate::text!("unsupported"),
            Self::Cancelled => crate::text!("cancelled"),
            Self::Internal => crate::text!("internal"),
        }
    }
}

impl fmt::Display for Category {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a failed operation may be repeated without asking the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Retry {
    /// Never retried automatically.
    Never,
    /// Retried once, after the access token has been refreshed.
    OnceAfterTokenRefresh,
    /// Retried with backoff (ARC-052) when the request is idempotent (ARC-053).
    WithBackoff,
    /// Retried with backoff, but only when the request is idempotent or carries a precondition
    /// that makes a repeat safe (ARC-053).
    WithBackoffIfIdempotent,
}

/// A stable, machine-readable error code such as `egress.host_not_allowed`.
///
/// Codes are what tests, the translation catalog and diagnostics key on, so they never change
/// once released. A code is two to four dot-separated segments; each segment starts with a
/// lower-case ASCII letter and continues with lower-case letters, digits and single underscores.
/// Create one with [`error_code!`](crate::error_code), which checks the shape while compiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ErrorCode(StaticText);

impl ErrorCode {
    /// The code [`Literal::TEXT`] of `L` names. Like [`StaticText::new`] it takes no value, so
    /// only compile-time text can be a code, and a malformed one fails to compile.
    /// [`error_code!`](crate::error_code) is the usual way to call it.
    #[must_use]
    pub const fn new<L: Literal>() -> Self {
        const {
            assert!(
                Self::is_well_formed(L::TEXT),
                "not an error code: two to four dot-separated segments of lower-case letters, \
                 digits and single underscores"
            );
        }
        Self(StaticText::new::<L>())
    }

    /// The code as text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0.as_str()
    }

    /// The code as [`StaticText`].
    #[must_use]
    pub const fn text(self) -> StaticText {
        self.0
    }

    /// Whether `code` has the shape of an error code (see the type's documentation). A `const fn`
    /// so that [`error_code!`](crate::error_code) can reject a malformed code while compiling.
    #[must_use]
    pub const fn is_well_formed(code: &str) -> bool {
        let mut rest = code.as_bytes();
        let mut segments = 1_usize;
        let mut at_segment_start = true;
        let mut after_underscore = false;
        while let [byte, tail @ ..] = rest {
            let byte = *byte;
            rest = tail;
            if at_segment_start {
                if !byte.is_ascii_lowercase() {
                    return false;
                }
                at_segment_start = false;
            } else if byte == b'.' {
                if after_underscore {
                    return false;
                }
                segments = segments.saturating_add(1);
                at_segment_start = true;
            } else if byte == b'_' {
                if after_underscore {
                    return false;
                }
                after_underscore = true;
            } else if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
                after_underscore = false;
            } else {
                return false;
            }
        }
        !at_segment_start && !after_underscore && segments >= 2 && segments <= 4
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.as_str())
    }
}

/// Builds an [`ErrorCode`] constant from a string literal, and fails to compile if the literal
/// is not shaped like an error code.
///
/// ```
/// use firecraft_model::{ErrorCode, error_code};
///
/// const NOT_FOUND: ErrorCode = error_code!("store.record.not_found");
/// assert_eq!(NOT_FOUND.as_str(), "store.record.not_found");
/// ```
///
/// ```compile_fail
/// use firecraft_model::error_code;
///
/// let bad = error_code!("Not A Code");
/// ```
///
/// It builds the code the way [`text!`](crate::text) builds text, so run-time text cannot become
/// a code either:
///
/// ```compile_fail
/// use firecraft_model::error_code;
///
/// let code = String::from("a.b");
/// let _ = error_code!(code.as_str());
/// ```
#[macro_export]
macro_rules! error_code {
    ($code:literal) => {{
        struct Code;
        impl $crate::Literal for Code {
            const TEXT: &'static str = {
                assert!(
                    $crate::ErrorCode::is_well_formed($code),
                    concat!("error_code!: not an error code: ", $code),
                );
                $code
            };
        }
        const CODE: $crate::ErrorCode = $crate::ErrorCode::new::<Code>();
        CODE
    }};
}

/// The name a Rust type declares for one of its fields or variants, as serde hands it to a
/// deserializer: the one text in a fact that is not a [`StaticText`].
///
/// Serde passes such names as `&'static str`, which the type system cannot tell from run-time
/// text made static, so this type is fenced twice: [`DeclaredName::new`] is on the
/// `disallowed-methods` list of `clippy.toml`, with one allowance in the engine's parameter
/// deserializer; and it accepts only the shape of a declared name (1 to 64 ASCII letters, digits,
/// `_` and `-`), so that no path, address, URL, dotted token or text with spaces gets through.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeclaredName(&'static str);

impl DeclaredName {
    /// The longest name accepted.
    pub const MAX_LEN: usize = 64;

    /// `name`, if it has the shape of a declared name. Only the engine's parameter deserializer
    /// may call this (see the type's documentation).
    #[must_use]
    pub fn new(name: &'static str) -> Option<Self> {
        let shaped = !name.is_empty()
            && name.len() <= Self::MAX_LEN
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        shaped.then_some(Self(name))
    }

    /// The name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Debug for DeclaredName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

/// One item of a [`FactValue::List`]: a text fixed in the source or a number, so that a list
/// holds nothing a single fact could not (SEC-059, ARC-081).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FactItem {
    /// Text fixed at compile time; the empty text where the item does not apply.
    Static(StaticText),
    /// An unsigned number, such as a count or a threshold.
    Unsigned(u64),
}

impl FactItem {
    /// The text of a textual item, `None` for a number.
    #[must_use]
    pub const fn as_text(&self) -> Option<&'static str> {
        match self {
            Self::Static(text) => Some(text.as_str()),
            Self::Unsigned(_) => None,
        }
    }
}

impl fmt::Display for FactItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(text) => write!(f, "{}", Escaped(text.as_str())),
            Self::Unsigned(number) => write!(f, "{number}"),
        }
    }
}

impl From<StaticText> for FactItem {
    fn from(value: StaticText) -> Self {
        Self::Static(value)
    }
}

impl From<u64> for FactItem {
    fn from(value: u64) -> Self {
        Self::Unsigned(value)
    }
}

/// The value of one diagnostic fact. There is deliberately no variant for text known only at run
/// time: see the module documentation.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FactValue {
    /// Text fixed at compile time, such as the name of a rule or a field.
    Static(StaticText),
    /// The declared name of a field or variant (see [`DeclaredName`]).
    Declared(DeclaredName),
    /// An unsigned number, such as an HTTP status, a size or a count.
    Unsigned(u64),
    /// A signed number.
    Signed(i64),
    /// A flag.
    Flag(bool),
    /// Several values of one fact, in an order the fact's name gives a meaning, such as the
    /// confirmations an invocation still needs (SEC-059).
    List(Vec<FactItem>),
}

impl fmt::Display for FactValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(text) => write!(f, "{}", Escaped(text.as_str())),
            Self::Declared(name) => write!(f, "{}", Escaped(name.as_str())),
            Self::Unsigned(number) => write!(f, "{number}"),
            Self::Signed(number) => write!(f, "{number}"),
            Self::Flag(flag) => write!(f, "{flag}"),
            Self::List(items) => {
                f.write_str("[")?;
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{item}")?;
                }
                f.write_str("]")
            }
        }
    }
}

impl FactValue {
    /// The text of a textual value, `None` for a number, a flag or a list.
    #[must_use]
    pub const fn as_text(&self) -> Option<&'static str> {
        match self {
            Self::Static(text) => Some(text.as_str()),
            Self::Declared(name) => Some(name.as_str()),
            Self::Unsigned(_) | Self::Signed(_) | Self::Flag(_) | Self::List(_) => None,
        }
    }

    /// The items of a list, `None` for any other value.
    #[must_use]
    pub fn as_list(&self) -> Option<&[FactItem]> {
        match self {
            Self::List(items) => Some(items),
            _ => None,
        }
    }
}

impl From<StaticText> for FactValue {
    fn from(value: StaticText) -> Self {
        Self::Static(value)
    }
}

impl From<DeclaredName> for FactValue {
    fn from(value: DeclaredName) -> Self {
        Self::Declared(value)
    }
}

impl From<u64> for FactValue {
    fn from(value: u64) -> Self {
        Self::Unsigned(value)
    }
}

impl From<u32> for FactValue {
    fn from(value: u32) -> Self {
        Self::Unsigned(u64::from(value))
    }
}

impl From<u16> for FactValue {
    fn from(value: u16) -> Self {
        Self::Unsigned(u64::from(value))
    }
}

impl From<usize> for FactValue {
    fn from(value: usize) -> Self {
        Self::Unsigned(u64::try_from(value).unwrap_or(u64::MAX))
    }
}

impl From<i64> for FactValue {
    fn from(value: i64) -> Self {
        Self::Signed(value)
    }
}

impl From<bool> for FactValue {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

impl From<Vec<FactItem>> for FactValue {
    fn from(value: Vec<FactItem>) -> Self {
        Self::List(value)
    }
}

/// One named diagnostic fact, such as `status = 503` or `rule = "https_required"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Fact {
    /// The fact's name, fixed at compile time.
    pub name: StaticText,
    /// Its value.
    pub value: FactValue,
}

/// The error every FireCraft operation returns.
///
/// It is small and cheap to clone, so that fakes can hand out the same scripted error many
/// times. Its [`Display`](fmt::Display) form is for logs and diagnostics only: the category, the
/// code and the facts, never a sentence for the user.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Error {
    category: Category,
    code: ErrorCode,
    facts: Vec<Fact>,
}

impl Error {
    /// An error of `category`, identified by `code`, with no facts yet.
    #[must_use]
    pub const fn new(category: Category, code: ErrorCode) -> Self {
        Self {
            category,
            code,
            facts: Vec::new(),
        }
    }

    /// Adds a diagnostic fact. Facts keep the order in which they were added.
    #[must_use]
    pub fn with_fact(mut self, name: StaticText, value: impl Into<FactValue>) -> Self {
        self.facts.push(Fact {
            name,
            value: value.into(),
        });
        self
    }

    /// The category.
    #[must_use]
    pub const fn category(&self) -> Category {
        self.category
    }

    /// The stable code.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        self.code
    }

    /// The diagnostic facts, in the order they were added.
    #[must_use]
    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }

    /// The first fact called `name`, if any.
    #[must_use]
    pub fn fact(&self, name: &str) -> Option<FactValue> {
        self.facts
            .iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.clone())
    }

    /// Whether this error may be retried automatically, from its category (spec 002, section 9).
    #[must_use]
    pub const fn retry(&self) -> Retry {
        self.category.retry()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.category, self.code)?;
        for fact in &self.facts {
            write!(f, " {}={}", Escaped(fact.name.as_str()), fact.value)?;
        }
        Ok(())
    }
}

impl StdError for Error {}

#[cfg(test)]
mod tests {
    use super::{Category, DeclaredName, Error, ErrorCode, FactItem, FactValue, Retry};
    use crate::text;

    #[test]
    fn retry_follows_the_table() {
        firecraft_testkit::covers!("ARC-050", "ARC-053");
        let expected = [
            (Category::Auth, Retry::OnceAfterTokenRefresh),
            (Category::Permission, Retry::Never),
            (Category::NotFound, Retry::Never),
            (Category::Conflict, Retry::Never),
            (Category::Quota, Retry::WithBackoff),
            (Category::Network, Retry::WithBackoffIfIdempotent),
            (Category::InvalidInput, Retry::Never),
            (Category::Unsupported, Retry::Never),
            (Category::Cancelled, Retry::Never),
            (Category::Internal, Retry::Never),
        ];
        assert_eq!(expected.len(), Category::ALL.len());
        for (category, retry) in expected {
            assert_eq!(category.retry(), retry, "{category}");
            let error = Error::new(category, crate::error_code!("test.code"));
            assert_eq!(error.retry(), retry);
        }
    }

    #[test]
    fn category_names_are_distinct_and_lower_case() {
        firecraft_testkit::covers!("ARC-050");
        let mut names: Vec<&str> = Category::ALL.iter().map(|c| c.as_str()).collect();
        for name in &names {
            assert!(ErrorCode::is_well_formed(&format!("x.{name}")), "{name}");
        }
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Category::ALL.len());
    }

    #[test]
    fn accepts_well_formed_codes() {
        firecraft_testkit::covers!("ARC-050");
        for code in [
            "a.b",
            "egress.host_not_allowed",
            "network.tls.certificate",
            "a1.b2.c3.d4",
            "http.status_5xx",
        ] {
            assert!(ErrorCode::is_well_formed(code), "{code}");
        }
    }

    #[test]
    fn rejects_malformed_codes() {
        firecraft_testkit::covers!("ARC-050");
        for code in [
            "",
            "single",
            "a.",
            ".a",
            "a..b",
            "A.b",
            "a.B",
            "1a.b",
            "a._b",
            "a.b_",
            "a.b__c",
            "a.b-c",
            "a.b c",
            "a.b.c.d.e",
            "a.b\n",
            "é.b",
        ] {
            assert!(!ErrorCode::is_well_formed(code), "{code:?}");
        }
    }

    #[test]
    fn display_shows_category_code_and_facts_only() {
        firecraft_testkit::covers!("SEC-040");
        let error = Error::new(Category::Network, crate::error_code!("network.timeout"))
            .with_fact(text!("phase"), text!("connect"))
            .with_fact(text!("status"), 503_u16)
            .with_fact(text!("idempotent"), true);
        assert_eq!(
            error.to_string(),
            "network: network.timeout phase=connect status=503 idempotent=true"
        );
        assert_eq!(error.fact("status"), Some(FactValue::Unsigned(503)));
        assert_eq!(error.fact("missing"), None);
        assert_eq!(error.facts().len(), 3);
        assert_eq!(error.code().text(), "network.timeout");
    }

    /// A list holds texts fixed in the source and numbers, each shown as it would be alone.
    #[test]
    fn a_list_fact_shows_its_items_in_order() {
        firecraft_testkit::covers!("ARC-081");
        let items = vec![
            FactItem::from(text!("erase")),
            FactItem::from(1000_u64),
            FactItem::from(text!("")),
            FactItem::from(text!("one\ntwo")),
        ];
        let error = Error::new(Category::InvalidInput, crate::error_code!("a.b"))
            .with_fact(text!("confirm"), items.clone());
        assert_eq!(
            error.to_string(),
            "invalid_input: a.b confirm=[erase,1000,,one\\ntwo]"
        );
        let value = error.fact("confirm").unwrap();
        assert_eq!(value.as_list(), Some(items.as_slice()));
        assert_eq!(value.as_text(), None);
        assert_eq!(items[0].as_text(), Some("erase"));
        assert_eq!(items[1].as_text(), None);
        assert_eq!(FactValue::Flag(true).as_list(), None);
    }

    #[test]
    fn a_fact_with_a_line_break_stays_on_one_line() {
        firecraft_testkit::covers!("SEC-040");
        let error = Error::new(Category::Internal, crate::error_code!("a.b"))
            .with_fact(text!("note"), text!("one\ntwo"));
        assert_eq!(error.to_string(), "internal: a.b note=one\\ntwo");
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the test checks the one constructor the ban fences in"
    )]
    fn a_declared_name_has_the_shape_of_a_name_only() {
        firecraft_testkit::covers!("SEC-040");
        for name in ["to", "page_size", "pageSize", "kebab-case", "a1"] {
            assert_eq!(
                DeclaredName::new(name).map(DeclaredName::as_str),
                Some(name)
            );
        }
        let long: &'static str =
            "a234567890123456789012345678901234567890123456789012345678901234x";
        for name in ["", "a.b", "a b", "a@b", "a/b", "é", "a\n", long] {
            assert!(DeclaredName::new(name).is_none(), "{name:?}");
        }
        let value = FactValue::from(DeclaredName::new("to").unwrap());
        assert_eq!(value.as_text(), Some("to"));
        assert_eq!(FactValue::Unsigned(1).as_text(), None);
    }
}
