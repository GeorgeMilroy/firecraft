//! The catalog checker (UX-348): finds every `tr!` call and every `key!` literal in Rust sources
//! and checks catalogs against them.
//!
//! It reports, per language:
//!
//! - a catalog message that no call uses;
//! - a translation whose placeholders differ from the English text (in a plural message,
//!   `{count}` may be left out of any form, as at the call site);
//! - a malformed placeholder in a translation;
//! - a plural message that lacks a form the language's CLDR rules need, or has a form they never
//!   select;
//! - a message that is plural in the catalog but plain text at the call site, or the reverse;
//! - for a catalog marked `complete`, a message it lacks.
//!
//! It also reports a source it cannot read, a `tr!` call it cannot parse, and one English text
//! used both as a plural and as a plain message. So that no call escapes it unseen, it reports
//! too:
//!
//! - a `tr!` call inside a `macro_rules!` body whose arguments use a `$` variable, since its key
//!   is known only where the macro is used, and the checker does not expand macros;
//! - `tr` or `firecraft_i18n` imported under another name, since calls through that name are
//!   not found;
//! - a direct call of `__tr!`, the helper behind `tr!`.
//!
//! A call counts when it is written `tr!`, `firecraft_i18n::tr!`, `::firecraft_i18n::tr!` or,
//! inside this crate, `crate::tr!`. A `tr!` reached through any other path is another macro and
//! is not counted. `tr!` in documentation comments is example text, not a call, and is not
//! counted either.
//!
//! A `key!` literal counts as a text message without arguments, used where it is written, by the
//! same path rules (`key!`, `firecraft_i18n::key!`, `::firecraft_i18n::key!`, `crate::key!`).
//! The same problems are reported for it: a `$` variable in a `macro_rules!` body, an argument
//! that is not one string literal, and `key` imported under another name.
//!
//! The checker is available to other crates' tests through the `checker` feature; the crate's
//! own tests run it over the crate's sources and catalogs. It parses sources with `syn`, so that
//! keys are read exactly as the compiler reads them (escapes, raw strings) and argument
//! expressions of any shape are skipped correctly.
//!
//! # For the hard-coded-text scan of the `ui` crate (ARC-070)
//!
//! That scan walks a `syn` syntax tree and must not flag the literals inside `tr!`. It can use
//! [`is_tr_macro`] to recognise a call, [`parse_call`] to read one, and the re-exported [`syn`]
//! and [`proc_macro2`], so that its syntax tree types are the ones this module uses. `syn` does
//! not look inside macro calls, so a scan that also wants calls nested in other macros (such as
//! `format!` or `vec!`) can do what [`find_calls`] does: walk the token stream.

use core::fmt;
use core::str::FromStr as _;
use std::collections::{BTreeMap, BTreeSet};

use proc_macro2::{TokenStream, TokenTree};
use syn::parse::{Parse, ParseStream};
use syn::{Expr, Ident, LitStr, Token};

pub use proc_macro2;
pub use syn;

use crate::catalog::{Catalog, Message as Translation};
use crate::language::Language;
use crate::placeholder::placeholders;
use crate::plural::{Category, categories};

/// What a `tr!` call says, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The context, or empty.
    pub context: String,
    /// The English text; for a plural message, its `other` form.
    pub key: String,
    /// The English `one` form of a plural message; `None` for a text message.
    pub one: Option<String>,
    /// The argument names, `count` included for a plural message.
    pub arguments: Vec<String>,
}

impl Message {
    #[must_use]
    pub fn is_plural(&self) -> bool {
        self.one.is_some()
    }
}

/// A `tr!` call and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub file: String,
    /// Counted from 1.
    pub line: usize,
    pub message: Message,
}

/// Something the checker found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// A source file that is not valid Rust tokens.
    UnreadableSource { file: String, reason: String },
    /// A `tr!` call whose arguments do not have a `tr!` shape.
    UnreadableCall {
        file: String,
        line: usize,
        reason: String,
    },
    /// One English text used both as a plural and as a plain message.
    MixedUse {
        context: String,
        key: String,
        plural_at: String,
        text_at: String,
    },
    /// A catalog message no call uses.
    Unused {
        language: String,
        context: String,
        key: String,
    },
    /// A message a complete catalog lacks.
    Missing {
        language: String,
        context: String,
        key: String,
    },
    /// A translation, or one plural form of it, whose placeholders differ from English.
    PlaceholdersDiffer {
        language: String,
        context: String,
        key: String,
        form: Option<Category>,
        english: Vec<String>,
        translation: Vec<String>,
    },
    /// A brace in a translation that is neither doubled nor part of a `{name}` placeholder.
    Malformed {
        language: String,
        context: String,
        key: String,
        form: Option<Category>,
    },
    /// A plural message without a form the language needs.
    MissingForm {
        language: String,
        context: String,
        key: String,
        form: Category,
    },
    /// A plural form the language never selects.
    UnusedForm {
        language: String,
        context: String,
        key: String,
        form: Category,
    },
    /// A plural translation of a text message, or the reverse.
    KindDiffers {
        language: String,
        context: String,
        key: String,
        plural_in_source: bool,
    },
    /// A language whose tag has no CLDR plural rules.
    NoPluralRules { language: String },
    /// A `tr!` call inside a `macro_rules!` body whose arguments use a `$` variable. Its key is
    /// known only where the macro is used, so the call is not checked.
    MacroVariable { file: String, line: usize },
    /// `use ... tr as other` or `use firecraft_i18n as other`: calls through the other name are
    /// not found.
    RenamedImport {
        file: String,
        line: usize,
        /// `tr` or `firecraft_i18n`.
        item: String,
        alias: String,
    },
    /// A direct call of `__tr!`, the helper behind `tr!`, which skips the checks `tr!` makes.
    InternalMacro { file: String, line: usize },
}

/// `"key"`, or `"key" (context "…")`.
struct Shown<'a>(&'a str, &'a str);

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(context, key) = self;
        write!(f, "{key:?}")?;
        if !context.is_empty() {
            write!(f, " (context {context:?})")?;
        }
        Ok(())
    }
}

/// ` form `many``, or nothing.
struct Form(Option<Category>);

impl fmt::Display for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(category) => write!(f, ", form `{}`", category.name()),
            None => Ok(()),
        }
    }
}

fn braces(names: &[String]) -> String {
    if names.is_empty() {
        return String::from("none");
    }
    names
        .iter()
        .map(|name| format!("{{{name}}}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnreadableSource { file, reason } => {
                write!(f, "{file}: cannot read the source: {reason}")
            }
            Self::UnreadableCall { file, line, reason } => {
                write!(f, "{file}:{line}: cannot read this tr! call: {reason}")
            }
            Self::MixedUse {
                context,
                key,
                plural_at,
                text_at,
            } => write!(
                f,
                "{} is a plural message at {plural_at} and plain text at {text_at}; a catalog \
                 can translate it only one way",
                Shown(context, key)
            ),
            Self::Unused {
                language,
                context,
                key,
            } => write!(
                f,
                "{language}: {} is not used by any tr! call",
                Shown(context, key)
            ),
            Self::Missing {
                language,
                context,
                key,
            } => write!(
                f,
                "{language}: {} is missing from a catalog marked complete",
                Shown(context, key)
            ),
            Self::PlaceholdersDiffer {
                language,
                context,
                key,
                form,
                english,
                translation,
            } => write!(
                f,
                "{language}: {}{}: the placeholders differ from English: English has {}, the \
                 translation has {}",
                Shown(context, key),
                Form(*form),
                braces(english),
                braces(translation)
            ),
            Self::Malformed {
                language,
                context,
                key,
                form,
            } => write!(
                f,
                "{language}: {}{}: malformed placeholder; write {{name}}, or {{{{ and }}}} for \
                 a literal brace",
                Shown(context, key),
                Form(*form)
            ),
            Self::MissingForm {
                language,
                context,
                key,
                form,
            } => write!(
                f,
                "{language}: {} lacks the plural form `{}`, which this language needs",
                Shown(context, key),
                form.name()
            ),
            Self::UnusedForm {
                language,
                context,
                key,
                form,
            } => write!(
                f,
                "{language}: {} has the plural form `{}`, which this language never uses",
                Shown(context, key),
                form.name()
            ),
            Self::KindDiffers {
                language,
                context,
                key,
                plural_in_source,
            } => {
                let (source, catalog) = if *plural_in_source {
                    ("plural", "plain text")
                } else {
                    ("plain text", "plural")
                };
                write!(
                    f,
                    "{language}: {} is {source} in the source but {catalog} in the catalog",
                    Shown(context, key)
                )
            }
            Self::NoPluralRules { language } => {
                write!(f, "{language}: no CLDR plural rules for this language tag")
            }
            Self::MacroVariable { file, line } => write!(
                f,
                "{file}:{line}: this tr! call in a macro_rules! body takes `$` variables, so its \
                 message cannot be checked; pass the macro the translated text instead"
            ),
            Self::RenamedImport {
                file,
                line,
                item,
                alias,
            } => write!(
                f,
                "{file}:{line}: `{item}` is imported as `{alias}`; import `{item}` under its own \
                 name, so the catalog check can find its calls"
            ),
            Self::InternalMacro { file, line } => write!(
                f,
                "{file}:{line}: __tr! is the helper behind tr! and skips its checks; call tr! \
                 instead"
            ),
        }
    }
}

/// Whether a macro call is this crate's `tr!`: written `tr!`, `firecraft_i18n::tr!`,
/// `::firecraft_i18n::tr!`, or `crate::tr!` (inside this crate). Another path ending in `tr` names
/// another macro.
#[must_use]
pub fn is_tr_macro(mac: &syn::Macro) -> bool {
    let segments: Vec<String> = mac
        .path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect();
    let Some((last, prefix)) = segments.split_last() else {
        return false;
    };
    last == "tr" && names_this_crate(prefix, mac.path.leading_colon.is_some())
}

/// Whether the path before `tr` in a macro call leads to this crate.
fn names_this_crate(prefix: &[String], leading_colons: bool) -> bool {
    match prefix {
        [] => !leading_colons,
        [only] => only == CRATE || (only == "crate" && !leading_colons),
        _ => false,
    }
}

/// This crate's name as other crates' sources write it.
const CRATE: &str = "firecraft_i18n";

/// Reads the arguments of a `tr!` call: the tokens between its parentheses.
///
/// # Errors
///
/// When the tokens do not have the shape of a `tr!` call.
pub fn parse_call(tokens: TokenStream) -> syn::Result<Message> {
    syn::parse2::<Message>(tokens)
}

impl Parse for Message {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let context = labelled(input, "context")?.unwrap_or_default();
        let mut arguments = Vec::new();
        let (key, one) = match labelled(input, "one")? {
            Some(one) => {
                let other = labelled(input, "other")?
                    .ok_or_else(|| input.error("expected `other: \"...\"` after the `one` form"))?;
                let count: Ident = input.parse()?;
                if count != "count" {
                    return Err(syn::Error::new(count.span(), "expected `count = ...`"));
                }
                input.parse::<Token![=]>()?;
                input.parse::<Expr>()?;
                arguments.push(String::from("count"));
                (other, Some(one))
            }
            None => (input.parse::<LitStr>()?.value(), None),
        };
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let name: Ident = input.parse()?;
            input.parse::<Token![=]>()?;
            input.parse::<Expr>()?;
            arguments.push(name.to_string());
        }
        Ok(Self {
            context,
            key,
            one,
            arguments,
        })
    }
}

/// Reads the argument of a `key!` call, one string literal, as a text message without
/// arguments.
///
/// # Errors
///
/// When the tokens are not one string literal.
pub fn parse_key(tokens: TokenStream) -> syn::Result<Message> {
    let key = syn::parse2::<LitStr>(tokens)?.value();
    Ok(Message {
        context: String::new(),
        key,
        one: None,
        arguments: Vec::new(),
    })
}

/// `label: "text",` at the start of `input`, if it is there.
fn labelled(input: ParseStream<'_>, label: &str) -> syn::Result<Option<String>> {
    let fork = input.fork();
    let present = fork.parse::<Ident>().is_ok_and(|ident| ident == label) && fork.peek(Token![:]);
    if !present {
        return Ok(None);
    }
    input.parse::<Ident>()?;
    input.parse::<Token![:]>()?;
    let text = input.parse::<LitStr>()?.value();
    if !input.is_empty() {
        input.parse::<Token![,]>()?;
    }
    Ok(Some(text))
}

/// Every `tr!` call in one source file, including calls inside other macros, such as
/// `assert_eq!(tr!("Open"), …)`, and inside `macro_rules!` bodies. A call there whose arguments
/// use a `$` variable cannot be read; it is reported as a problem, as are a renamed import and a
/// direct call of `__tr!` (see the [module documentation](self)).
///
/// # Errors
///
/// A problem for a file that is not valid Rust tokens, with the line and column where reading
/// stopped. A call that cannot be parsed is returned in the list of problems, beside the calls
/// that could.
pub fn find_calls(file: &str, source: &str) -> Result<(Vec<Call>, Vec<Problem>), Problem> {
    let tokens = TokenStream::from_str(source).map_err(|error| {
        let start = error.span().start();
        Problem::UnreadableSource {
            file: file.to_owned(),
            reason: format!(
                "{error} at line {}, column {}",
                start.line,
                start.column.saturating_add(1)
            ),
        }
    })?;
    let mut found = Found {
        file,
        calls: Vec::new(),
        problems: Vec::new(),
    };
    found.walk(tokens);
    Ok((found.calls, found.problems))
}

/// What the walk over one file has found so far.
struct Found<'a> {
    file: &'a str,
    calls: Vec<Call>,
    problems: Vec<Problem>,
}

impl Found<'_> {
    fn walk(&mut self, tokens: TokenStream) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        for (position, tree) in trees.iter().enumerate() {
            let after = position.saturating_add(1);
            match tree {
                // Arguments of a call, macro bodies and blocks may all hold further calls.
                TokenTree::Group(group) => self.walk(group.stream()),
                TokenTree::Ident(keyword) if keyword == "use" => {
                    self.check_import(trees.get(after..).unwrap_or_default());
                }
                TokenTree::Ident(name) => {
                    if let (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(arguments))) =
                        (trees.get(after), trees.get(position.saturating_add(2)))
                        && bang.as_char() == '!'
                    {
                        self.macro_call(name, &path_before(&trees, position), arguments.stream());
                    }
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    fn macro_call(&mut self, name: &Ident, path: &MacroPath, arguments: TokenStream) {
        let line = name.span().start().line;
        let file = self.file.to_owned();
        if name == "__tr" {
            // `$crate::__tr!` is the expansion of `tr!` itself.
            if path.segments != ["$crate"] {
                self.problems.push(Problem::InternalMacro { file, line });
            }
            return;
        }
        let is_key = name == "key";
        if (name != "tr" && !is_key) || !names_this_crate(&path.segments, path.leading_colons) {
            return;
        }
        if has_dollar(arguments.clone()) {
            self.problems.push(Problem::MacroVariable { file, line });
            return;
        }
        let parsed = if is_key {
            parse_key(arguments)
        } else {
            parse_call(arguments)
        };
        match parsed {
            Ok(message) => self.calls.push(Call {
                file,
                line,
                message,
            }),
            Err(error) => self.problems.push(Problem::UnreadableCall {
                file,
                line,
                reason: error.to_string(),
            }),
        }
    }

    /// Reports `tr as other` and `firecraft_i18n as other` in the `use` declaration that starts
    /// with `rest`.
    fn check_import(&mut self, rest: &[TokenTree]) {
        let declaration: Vec<TokenTree> = rest
            .iter()
            .take_while(|tree| !matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ';'))
            .cloned()
            .collect();
        let flat = flatten(declaration.into_iter().collect());
        for window in flat.windows(3) {
            if let [
                TokenTree::Ident(item),
                TokenTree::Ident(keyword),
                TokenTree::Ident(alias),
            ] = window
                && keyword == "as"
                && (item == "tr" || item == "key" || item == CRATE)
                && alias != item
            {
                self.problems.push(Problem::RenamedImport {
                    file: self.file.to_owned(),
                    line: alias.span().start().line,
                    item: item.to_string(),
                    alias: alias.to_string(),
                });
            }
        }
    }
}

/// The path written before a macro name: its segments (`$crate` as one), and whether it starts
/// with `::`.
struct MacroPath {
    segments: Vec<String>,
    leading_colons: bool,
}

/// The path before the macro name at `position` in `trees`, read backwards over `segment ::`.
fn path_before(trees: &[TokenTree], position: usize) -> MacroPath {
    let mut segments = Vec::new();
    let mut leading_colons = false;
    let mut at = position;
    let back = |at: usize, by: usize| at.checked_sub(by).and_then(|index| trees.get(index));
    loop {
        let colons = matches!(
            (back(at, 2), back(at, 1)),
            (Some(TokenTree::Punct(first)), Some(TokenTree::Punct(second)))
                if first.as_char() == ':' && second.as_char() == ':'
        );
        if !colons {
            break;
        }
        match back(at, 3) {
            Some(TokenTree::Ident(segment)) => {
                at = at.saturating_sub(3);
                let dollar =
                    matches!(back(at, 1), Some(TokenTree::Punct(punct)) if punct.as_char() == '$');
                if dollar && segment == "crate" {
                    segments.push(String::from("$crate"));
                    at = at.saturating_sub(1);
                } else {
                    segments.push(segment.to_string());
                }
            }
            _ => {
                leading_colons = true;
                break;
            }
        }
    }
    segments.reverse();
    MacroPath {
        segments,
        leading_colons,
    }
}

/// Whether the tokens hold a `$`, that is a macro variable, at any depth.
fn has_dollar(tokens: TokenStream) -> bool {
    flatten(tokens)
        .iter()
        .any(|tree| matches!(tree, TokenTree::Punct(punct) if punct.as_char() == '$'))
}

/// The tokens with every group replaced by its contents, at any depth.
fn flatten(tokens: TokenStream) -> Vec<TokenTree> {
    let mut flat = Vec::new();
    for tree in tokens {
        match tree {
            TokenTree::Group(group) => flat.extend(flatten(group.stream())),
            other => flat.push(other),
        }
    }
    flat
}

/// Checks `languages` against the `tr!` calls of `sources`, given as (file name, text) pairs.
/// The file name only appears in reports. English, which has no catalog, and the generated
/// pseudo-language are skipped.
#[must_use]
pub fn check_sources(sources: &[(&str, &str)], languages: &[Language]) -> Vec<Problem> {
    let mut calls = Vec::new();
    let mut problems = Vec::new();
    for (file, source) in sources {
        match find_calls(file, source) {
            Ok((found, unreadable)) => {
                calls.extend(found);
                problems.extend(unreadable);
            }
            Err(problem) => problems.push(problem),
        }
    }
    problems.extend(check(&calls, languages));
    problems
}

/// Checks `languages` against `calls`. English, which has no catalog, and the generated
/// pseudo-language are skipped.
#[must_use]
pub fn check(calls: &[Call], languages: &[Language]) -> Vec<Problem> {
    let mut problems = Vec::new();
    // One message per (context, key); the first call of each kind is kept for reports.
    let mut messages: BTreeMap<(&str, &str), &Call> = BTreeMap::new();
    for call in calls {
        let id = (call.message.context.as_str(), call.message.key.as_str());
        match messages.get(&id) {
            None => {
                messages.insert(id, call);
            }
            Some(first) if first.message.is_plural() != call.message.is_plural() => {
                let (plural, text) = if first.message.is_plural() {
                    (*first, call)
                } else {
                    (call, *first)
                };
                problems.push(Problem::MixedUse {
                    context: id.0.to_owned(),
                    key: id.1.to_owned(),
                    plural_at: format!("{}:{}", plural.file, plural.line),
                    text_at: format!("{}:{}", text.file, text.line),
                });
            }
            Some(_) => {}
        }
    }
    for language in languages {
        // English has no catalog, and the pseudo-language's text is generated from English.
        if *language != Language::ENGLISH && !language.is_pseudo() {
            check_catalog(language.catalog, &messages, &mut problems);
        }
    }
    problems
}

fn check_catalog(
    catalog: &Catalog,
    messages: &BTreeMap<(&str, &str), &Call>,
    problems: &mut Vec<Problem>,
) {
    let language = catalog.tag;
    let needed: BTreeSet<Category> = match categories(language) {
        Some(found) => found.into_iter().collect(),
        None => {
            problems.push(Problem::NoPluralRules {
                language: language.to_owned(),
            });
            BTreeSet::new()
        }
    };
    let mut translated: BTreeSet<(&str, &str)> = BTreeSet::new();
    for entry in catalog.entries {
        let id = (entry.context, entry.key);
        translated.insert(id);
        let Some(call) = messages.get(&id) else {
            problems.push(Problem::Unused {
                language: language.to_owned(),
                context: entry.context.to_owned(),
                key: entry.key.to_owned(),
            });
            continue;
        };
        let at = Place {
            language,
            context: entry.context,
            key: entry.key,
        };
        match (&entry.message, call.message.is_plural()) {
            (Translation::Text(text), false) => compare(&at, None, text, entry.key, problems),
            (Translation::Plural(forms), true) => {
                for category in Category::ALL {
                    match forms.get(category) {
                        Some(form) => {
                            compare(&at, Some(category), form, entry.key, problems);
                            if !needed.is_empty() && !needed.contains(&category) {
                                problems.push(at.unused_form(category));
                            }
                        }
                        None if needed.contains(&category) => {
                            problems.push(at.missing_form(category));
                        }
                        None => {}
                    }
                }
            }
            (_, plural_in_source) => problems.push(Problem::KindDiffers {
                language: language.to_owned(),
                context: entry.context.to_owned(),
                key: entry.key.to_owned(),
                plural_in_source,
            }),
        }
    }
    if catalog.complete {
        for (context, key) in messages.keys() {
            if !translated.contains(&(*context, *key)) {
                problems.push(Problem::Missing {
                    language: language.to_owned(),
                    context: (*context).to_owned(),
                    key: (*key).to_owned(),
                });
            }
        }
    }
}

/// The catalog message a problem is about.
struct Place<'a> {
    language: &'a str,
    context: &'a str,
    key: &'a str,
}

impl Place<'_> {
    fn missing_form(&self, form: Category) -> Problem {
        Problem::MissingForm {
            language: self.language.to_owned(),
            context: self.context.to_owned(),
            key: self.key.to_owned(),
            form,
        }
    }

    fn unused_form(&self, form: Category) -> Problem {
        Problem::UnusedForm {
            language: self.language.to_owned(),
            context: self.context.to_owned(),
            key: self.key.to_owned(),
            form,
        }
    }
}

/// Compares the placeholders of a translation (or one plural form) with the English key. In a
/// plural message `{count}` is optional on both sides, as at the call site.
fn compare(
    at: &Place<'_>,
    form: Option<Category>,
    translation: &str,
    english: &str,
    problems: &mut Vec<Problem>,
) {
    let Ok(found) = placeholders(translation) else {
        problems.push(Problem::Malformed {
            language: at.language.to_owned(),
            context: at.context.to_owned(),
            key: at.key.to_owned(),
            form,
        });
        return;
    };
    // The key compiled, so its placeholders are well formed.
    let expected = placeholders(english).unwrap_or_default();
    let names = |names: Vec<&str>| -> Vec<String> {
        let set: BTreeSet<&str> = names
            .into_iter()
            .filter(|name| form.is_none() || *name != "count")
            .collect();
        set.into_iter().map(str::to_owned).collect()
    };
    let (expected, found) = (names(expected), names(found));
    if expected != found {
        problems.push(Problem::PlaceholdersDiffer {
            language: at.language.to_owned(),
            context: at.context.to_owned(),
            key: at.key.to_owned(),
            form,
            english: expected,
            translation: found,
        });
    }
}

#[cfg(test)]
mod tests;
