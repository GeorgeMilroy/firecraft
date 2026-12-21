//! ARC-081: the two fences that the log facility's guarantee rests on, which the type system
//! cannot draw by itself. Every tracked `.rs` file is read as Rust tokens, so comments, doc
//! comments and string literals never count, and nested items, macro bodies and test modules do.
//!
//! - **`Literal` is implemented only by the model's macros.** `StaticText`, `ErrorCode` and the
//!   names of facts are built from `firecraft_model::Literal::TEXT`, a constant, so no value met
//!   at run time can become one; but a hand-written implementation could still take a constant
//!   that the macros refuse, such as `env!("CARGO_MANIFEST_DIR")`, which is text of the build
//!   machine. An `impl … Literal for …` may therefore appear only in [`LITERAL_FILES`], the files
//!   that define `text!`, `package_version!` and `error_code!`: the exception is where those
//!   macros are defined, not their names, so a macro of the same name elsewhere gets none.
//! - **Parameter types are read only through derived code.** The parameter reader
//!   (`crates/engine/src/params.rs`) turns the `&'static str` that a type's `Deserialize` hands
//!   it into a `DeclaredName`: through `de::Error::missing_field` and `duplicate_field`, and
//!   through the field and variant lists of `deserialize_struct` and `deserialize_enum`. Derived
//!   code passes only the names the type declares; hand-written code could pass run-time text
//!   made static. Hand-written code can reach the reader's deserializer, or the error type of its
//!   accessors, in only these ways, each refused in the product's crates (every `.rs` file under
//!   [`PRODUCT_DIRS`]) outside [`DESERIALIZE_FILES`]: an `impl … Deserialize for …`,
//!   `impl … DeserializeSeed for …` or `impl … Visitor for …`, and the serde attributes
//!   `deserialize_with` and `with`, which hand the deserializer to a function. `#[derive(Deserialize)]`
//!   is fine. The fence covers every product crate, not only the engine: any crate that depends
//!   on the engine can implement `Command`, and a parameter type's fields can be types of any
//!   crate it depends on.
//!
//! - **`Kept` is implemented only where the proof comes from** (CON-135). A rotated refresh
//!   token's access token is released only for a value of `firecraft_auth::google::Kept`, which
//!   the store hands out once it wrote the new token. The trait cannot be sealed across crates
//!   (the store depends on auth), so an `impl … Kept for …` may appear in the product only in
//!   [`KEPT_FILES`] (the store's keeping module and auth's test support) and in the test kit
//!   ([`KEPT_DIRS`]), which is never in a release build. It is refused under the rule's ID of its
//!   own, CON-135, with the same scan as the two fences above.
//!
//! The traits these fences protect are `Literal` (everywhere outside [`LITERAL_FILES`]), `Kept`
//! (in the product outside [`KEPT_FILES`] and [`KEPT_DIRS`]) and
//! serde's `Deserialize`, `DeserializeSeed` and `Visitor` (in the product outside
//! [`DESERIALIZE_FILES`]). Identifiers are compared without their raw prefix, so `r#Literal` and
//! `r#Deserialize` are the traits they name. Wherever a fence applies, a protected trait may not be renamed on
//! import (`use firecraft_model::Literal as L;`) or named in a type or trait alias
//! (`type L = dyn Literal;`), since an implementation through the new name would go unseen.
//!
//! # What a token scan could not see, refused in the product
//!
//! An `impl` item is seen when its keyword, its trait and its `for` are tokens of the file. A
//! macro can assemble one from pieces, so in the product's crates (every file under
//! [`PRODUCT_DIRS`], the parameter reader included) whatever could put a piece out of sight is
//! refused:
//!
//! - **In a `macro_rules!` body** (every arm's transcriber), a macro variable that could stand
//!   for the `impl` keyword, a trait path or `for`: one of kind `tt`, `ident`, `path`, `ty` or
//!   `item`, one the arm does not declare, or a repetition holding one. It is refused (a) in the
//!   trait position of an `impl` (`impl $t for …`, `impl serde::$t<'de> for …`); (b) in an
//!   `impl` header that has no `for` of its own, unless the variable is the whole header
//!   (`impl $t { … }`, an inherent impl of a type); and (c) at the start of an item or statement
//!   (after `;`, a block, an attribute, `pub` or `unsafe`), unless what follows it is an
//!   operator, a call, an index, a block after a single variable, or nothing: so `$i $t for $s
//!   { … }` and `$i Literal $f X { … }` are refused, `$value` and `$target.check(…)` are not.
//!   `$crate` is the defining crate, not a variable.
//! - **In a macro's arguments** (any `name!(…)` other than `macro_rules!`), at any depth: `impl`
//!   that neither begins an item with a body nor follows `:`, `->` or `&` as a type; `for` that
//!   is neither a `for` loop with its block, nor `for<…>`, nor the `for` of such an `impl`; and a
//!   protected trait's name, except in `derive(…)`. A macro of a dependency, which the scan does
//!   not read, could otherwise build the `impl` from them.
//! - A macro called through a macro variable (`$m!(…)`), which could be `include!` or a macro
//!   that builds an `impl`.
//! - An attribute whose name is a macro variable (`#[$a = "…"]`, `#[$k(…)]`), and a `path`,
//!   `cfg_attr`, `derive`, `doc` or `serde` attribute whose arguments hold one: such an
//!   attribute could bring in a file, a derive or a deserializer hook unseen.
//! - `#[path = "…"]` and `include!` naming a file that is not `.rs`, an absolute path, or a `.rs`
//!   file that is not tracked or that this check holds to fewer rules, since the scan reads
//!   tracked `.rs` files only; an `include!` whose path is not one string literal, or holds a
//!   `..` step; `include!` renamed on import; and `include!(concat!(env!("OUT_DIR"), "…"))`
//!   except exactly the forms of [`OUT_DIR_INCLUDES`], each in its own file.
//! - The crates of [`SCAN_BLIND_CRATES`], which paste identifiers or hand the deserializer to
//!   hand-written code, are banned in `deny.toml`, so that using one is a reviewed change there
//!   first.
//!
//! # What remains for review
//!
//! Code that the scan does not read as source. A build script or a procedural macro, of a
//! workspace crate or of a dependency, can generate anything, including an `impl` of a protected
//! trait; a new dependency, and with it its build script and macros, is reviewed under SEC-082
//! before it is added. Code that a build script writes under `OUT_DIR` is admitted only in the
//! forms [`OUT_DIR_INCLUDES`] lists, and its content is held to this rule only by the review of
//! the build script that writes it (the translation catalogs: tables of text, no trait
//! implementation).

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use super::telemetry::{Banned, check_bans_for};
use super::{Finding, finding};
use crate::markers::unraw;
use crate::sources::{Reference, scan_source};
use crate::{repo, specs};

const ID: &str = "ARC-081";

/// The files that may implement `Literal`: the macros that build compile-time text.
pub const LITERAL_FILES: &[&str] = &["crates/model/src/literal.rs", "crates/model/src/error.rs"];

/// The files of the product that may implement `firecraft_auth::google::Kept`, the proof that a
/// rotated refresh token was stored before its access token is released (CON-135): the store's
/// keeping module, whose `Written` is the proof, and auth's own test support. The test kit, which
/// is never in a release build, may too ([`KEPT_DIRS`]).
pub const KEPT_FILES: &[&str] = &[
    "crates/store/src/keeping.rs",
    "crates/auth/src/test_support.rs",
];

/// The directories whose files may implement `Kept`: the test kit's.
pub const KEPT_DIRS: &[&str] = &["crates/testkit/"];

/// The requirement of the `Kept` fence.
const KEPT_ID: &str = "CON-135";

/// The directories of the product's crates, whose files the parameter fence covers. `xtask` is
/// not part of the product: it is never linked into an app and runs no command.
pub const PRODUCT_DIRS: &[&str] = &["crates/", "apps/"];

/// The files of the product that may implement serde's traits by hand, each with the reason.
pub const DESERIALIZE_FILES: &[(&str, &str)] = &[(
    "crates/engine/src/params.rs",
    "the parameter reader itself: its deserializer is what derived code calls, and its own \
     visitor and seed read JSON values, not parameter types",
)];

/// The traits whose hand-written implementations the parameter fence refuses.
const SERDE_TRAITS: &[&str] = &["Deserialize", "DeserializeSeed", "Visitor"];

/// The serde attributes that hand a deserializer to a hand-written function.
const SERDE_HOOKS: &[&str] = &["deserialize_with", "with"];

/// The `include!(concat!(env!("OUT_DIR"), "…"))` forms of the product, each in the one file that
/// may hold it, with what the build script writes there. Each is the exact text after `OUT_DIR`;
/// any other form, or this one in another file, is refused.
pub const OUT_DIR_INCLUDES: &[(&str, &str, &str)] = &[
    (
        "crates/i18n/src/lib.rs",
        "/catalogs.rs",
        "the translation catalogs that crates/i18n/build.rs writes: tables of text",
    ),
    (
        "crates/i18n/src/lib.rs",
        "/test_catalogs.rs",
        "the test catalogs that crates/i18n/build.rs writes: tables of text",
    ),
];

/// The crates that `deny.toml` must ban for this rule: they paste identifiers into new ones or
/// hand serde's deserializer to hand-written code, out of sight of a token scan.
pub const SCAN_BLIND_CRATES: &[Banned] = &[
    Banned {
        name: "paste",
        reason: "pastes identifiers into new ones",
    },
    Banned {
        name: "pastey",
        reason: "is a fork of paste",
    },
    Banned {
        name: "paste-impl",
        reason: "is the procedural half of older paste releases",
    },
    Banned {
        name: "concat-idents",
        reason: "concatenates identifiers into new ones",
    },
    Banned {
        name: "with_builtin_macros",
        reason: "expands built-in macros inside other macros' arguments",
    },
    Banned {
        name: "macro_rules_attribute",
        reason: "applies a `macro_rules!` macro to an item as an attribute",
    },
    Banned {
        name: "serde_with",
        reason: "hands serde's deserializer to hand-written code",
    },
    Banned {
        name: "serde_with_macros",
        reason: "is the procedural half of serde_with",
    },
    Banned {
        name: "serde-aux",
        reason: "provides deserialization helpers for `deserialize_with`",
    },
];

/// The kinds of macro variable that can stand for the `impl` keyword, a trait path or `for`.
const OPEN_KINDS: &[&str] = &["tt", "ident", "path", "ty", "item"];

/// The attributes that could bring in a file, a derive or a deserializer hook through a macro
/// variable among their arguments.
const SENSITIVE_ATTRIBUTES: &[&str] = &["path", "cfg_attr", "derive", "doc", "serde"];

/// Which fences apply to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fences {
    literal: bool,
    serde: bool,
    /// `Kept` may not be implemented here.
    kept: bool,
    /// A file of the product's crates, where what the scan could not see is refused.
    product: bool,
}

impl Fences {
    fn of(path: &str) -> Self {
        let product = PRODUCT_DIRS.iter().any(|dir| path.starts_with(dir));
        Self {
            literal: !LITERAL_FILES.contains(&path),
            serde: product && !DESERIALIZE_FILES.iter().any(|(file, _)| *file == path),
            kept: product
                && !KEPT_FILES.contains(&path)
                && !KEPT_DIRS.iter().any(|dir| path.starts_with(dir)),
            product,
        }
    }

    /// Whether `name` is a trait one of the file's fences protects.
    fn protects(self, name: &str) -> bool {
        (self.literal && name == "Literal")
            || (self.serde && SERDE_TRAITS.contains(&name))
            || (self.kept && name == "Kept")
    }
}

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c)
}

fn is_ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if unraw(ident) == name)
}

/// The trait of an `impl … for …` header.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Implemented {
    /// Named: the last identifier of its path, without a raw prefix.
    Named(String),
    /// A macro variable (`$t`, `$($t)*`, or `#t` in `quote!`): known only where the macro is
    /// called.
    MacroVariable,
}

/// Whether `token` starts a macro variable after a `$` or `#`: an identifier other than `crate`
/// (`$crate::Literal` names the trait itself), or a group (`$($t)*`, `#(#t)*`).
fn starts_macro_variable(token: Option<&TokenTree>) -> bool {
    match token {
        Some(TokenTree::Ident(ident)) => unraw(ident) != "crate",
        Some(TokenTree::Group(_)) => true,
        _ => false,
    }
}

/// The trait named in the `impl` header that starts after `tokens[at]`, if the header has `for`:
/// the last identifier before `for` outside angle brackets, or a macro variable there, with its
/// line.
fn implemented_trait(tokens: &[TokenTree], at: usize) -> Option<(Implemented, usize)> {
    let mut depth = 0_usize;
    let mut last: Option<(Implemented, usize)> = None;
    let mut previous: Option<&TokenTree> = None;
    let header = tokens.get(at.checked_add(1)?..)?;
    let mut skip_next = false;
    for (index, token) in header.iter().enumerate() {
        if skip_next {
            skip_next = false;
            previous = Some(token);
            continue;
        }
        match token {
            // A const argument in braces (`Tr<{ 4 }>`) is part of the generics.
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace && depth > 0 => {}
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => return None,
            TokenTree::Punct(punct) if punct.as_char() == ';' => return None,
            TokenTree::Punct(punct)
                if depth == 0
                    && matches!(punct.as_char(), '$' | '#')
                    && starts_macro_variable(header.get(index.saturating_add(1))) =>
            {
                last = Some((Implemented::MacroVariable, punct.span().start().line));
                skip_next = true;
            }
            TokenTree::Punct(punct) if punct.as_char() == '<' => depth = depth.saturating_add(1),
            // The `>` of `->` (a function type in the generics) closes nothing.
            TokenTree::Punct(punct)
                if punct.as_char() == '>'
                    && !matches!(previous, Some(TokenTree::Punct(arrow))
                        if arrow.as_char() == '-' && arrow.spacing() == Spacing::Joint) =>
            {
                depth = depth.saturating_sub(1);
            }
            TokenTree::Ident(ident) if depth == 0 && ident == "for" => return last,
            TokenTree::Ident(ident) if depth == 0 => {
                last = Some((Implemented::Named(unraw(ident)), ident.span().start().line));
            }
            _ => {}
        }
        previous = Some(token);
    }
    None
}

/// The findings in `tokens` and every group inside them.
fn scan(tokens: &[TokenTree], fences: Fences, path: &str, out: &mut Vec<Finding>) {
    for (at, token) in tokens.iter().enumerate() {
        let next = at.checked_add(1).and_then(|index| tokens.get(index));
        match token {
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                scan(&inner, fences, path, out);
            }
            // `serde(…)`, in `#[serde(…)]` or `#[cfg_attr(…, serde(…))]`: its arguments.
            TokenTree::Ident(ident) if fences.serde && unraw(ident) == "serde" => {
                if let Some(TokenTree::Group(arguments)) = next
                    && arguments.delimiter() == Delimiter::Parenthesis
                {
                    serde_hooks(arguments.stream(), path, out);
                }
            }
            TokenTree::Ident(ident) if ident == "impl" => {
                let Some((implemented, line)) = implemented_trait(tokens, at) else {
                    continue;
                };
                let name = match implemented {
                    Implemented::Named(name) => name,
                    Implemented::MacroVariable => {
                        if fences.product {
                            out.push(finding(
                                path,
                                line,
                                ID,
                                "the trait of this `impl` is a macro variable, which this check \
                                 cannot see through: it could be `Literal` or one of serde's \
                                 traits; name the trait in the macro body",
                            ));
                        }
                        continue;
                    }
                };
                if fences.literal && name == "Literal" {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        format!(
                            "`Literal` is implemented by hand; only the macros of {} may \
                             implement it (text!, error_code!, package_version!), so that log \
                             text comes from source literals only",
                            LITERAL_FILES.join(" and ")
                        ),
                    ));
                }
                if fences.kept && name == "Kept" {
                    out.push(finding(
                        path,
                        line,
                        KEPT_ID,
                        format!(
                            "`Kept` is implemented by hand; only {} and the test kit may \
                             implement it, so that the only proof a rotated refresh token was \
                             stored is the store's own write",
                            KEPT_FILES.join(", ")
                        ),
                    ));
                }
                if fences.serde && SERDE_TRAITS.contains(&name.as_str()) {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        format!(
                            "`{name}` is implemented by hand in a product crate; derive it \
                             instead: the parameter reader makes the names that a parameter \
                             type's deserialization hands it into declared names, and only \
                             derived code is sure to hand over declared names (allowed only in \
                             {})",
                            allowed_serde_files()
                        ),
                    ));
                }
            }
            TokenTree::Ident(ident) if is_ident(next, "as") => {
                let name = unraw(ident);
                if fences.protects(&name) {
                    out.push(finding(
                        path,
                        ident.span().start().line,
                        ID,
                        format!(
                            "`{name}` is renamed on import, which would hide an \
                             implementation of it from this check; use the trait by its name"
                        ),
                    ));
                } else if fences.product && name == "include" {
                    out.push(finding(
                        path,
                        ident.span().start().line,
                        ID,
                        "`include` is renamed on import, which would hide the file it brings in \
                         from this check; call `include!` by its name",
                    ));
                }
            }
            // `type L = dyn Literal;`, `trait L = Literal;`: the trait under another name.
            TokenTree::Ident(ident)
                if matches!(unraw(ident).as_str(), "type" | "trait")
                    && matches!(next, Some(TokenTree::Ident(_))) =>
            {
                let definition = tokens
                    .get(at.saturating_add(2)..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|token| !is_punct(Some(token), ';') && !is_brace(token))
                    .skip_while(|token| !is_punct(Some(token), '='));
                if let Some(name) = definition
                    .filter_map(|token| protected_name(token, fences))
                    .next()
                {
                    out.push(finding(
                        path,
                        ident.span().start().line,
                        ID,
                        format!(
                            "an alias of `{name}`, which would hide an implementation of it from \
                             this check; use the trait by its name"
                        ),
                    ));
                }
            }
            TokenTree::Ident(ident)
                if fences.product && unraw(ident) == "macro_rules" && is_punct(next, '!') =>
            {
                if let Some(TokenTree::Group(body)) = tokens.get(at.saturating_add(3)) {
                    macro_rules_body(&tokens_of(body), path, out);
                }
            }
            TokenTree::Ident(ident) if fences.product && is_punct(next, '!') => {
                if let Some(TokenTree::Group(arguments)) = tokens.get(at.saturating_add(2)) {
                    let name = unraw(ident);
                    macro_arguments(&tokens_of(arguments), fences, &name, path, out);
                }
            }
            TokenTree::Punct(dollar)
                if fences.product
                    && dollar.as_char() == '$'
                    && starts_macro_variable(next)
                    && is_punct(tokens.get(at.saturating_add(2)), '!')
                    && matches!(tokens.get(at.saturating_add(3)), Some(TokenTree::Group(_))) =>
            {
                out.push(finding(
                    path,
                    dollar.span().start().line,
                    ID,
                    "a macro called through a macro variable (`$m!`), which this check cannot \
                     see through: it could be `include!` or a macro that builds an `impl`; call \
                     the macro by its name",
                ));
            }
            TokenTree::Punct(hash) if fences.product && hash.as_char() == '#' => {
                let attribute = match (next, tokens.get(at.saturating_add(2))) {
                    (Some(TokenTree::Group(group)), _) => Some(group),
                    (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(group)))
                        if bang.as_char() == '!' =>
                    {
                        Some(group)
                    }
                    _ => None,
                };
                if let Some(attribute) =
                    attribute.filter(|group| group.delimiter() == Delimiter::Bracket)
                {
                    attribute_variables(&tokens_of(attribute), path, out);
                }
            }
            _ => {}
        }
    }
}

fn tokens_of(group: &proc_macro2::Group) -> Vec<TokenTree> {
    group.stream().into_iter().collect()
}

fn is_brace(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Group(group) if group.delimiter() == Delimiter::Brace)
}

fn line_of(token: &TokenTree) -> usize {
    token.span().start().line
}

/// The protected trait that `token` names, or one inside it at any depth.
fn protected_name(token: &TokenTree, fences: Fences) -> Option<String> {
    match token {
        TokenTree::Ident(ident) => Some(unraw(ident)).filter(|name| fences.protects(name)),
        TokenTree::Group(group) => tokens_of(group)
            .iter()
            .find_map(|inner| protected_name(inner, fences)),
        _ => None,
    }
}

/// An attribute (the tokens inside `#[…]`) whose name is a macro variable, or a `path`,
/// `cfg_attr`, `derive`, `doc` or `serde` attribute whose arguments hold one. `serde` arguments
/// are reported by [`serde_hooks`] where the serde fence applies.
fn attribute_variables(attribute: &[TokenTree], path: &str, out: &mut Vec<Finding>) {
    let first = attribute.first();
    if is_punct(first, '$') && starts_macro_variable(attribute.get(1)) {
        out.push(finding(
            path,
            first.map_or(1, line_of),
            ID,
            "an attribute whose name is a macro variable, which this check cannot see through: \
             it could be `path`, `cfg_attr`, `derive`, `doc` or `serde`; write the attribute's \
             name in the macro body",
        ));
        return;
    }
    let Some(TokenTree::Ident(name)) = first else {
        return;
    };
    let name = unraw(name);
    if !SENSITIVE_ATTRIBUTES.contains(&name.as_str()) || name == "serde" {
        return;
    }
    let arguments: TokenStream = attribute.iter().skip(1).cloned().collect();
    if let Some(line) = dollar_variable(arguments) {
        out.push(finding(
            path,
            line,
            ID,
            format!(
                "the arguments of this `{name}` attribute hold a macro variable, which this check \
                 cannot see through: it could bring in a file, a derive or a deserializer hook; \
                 write the arguments out in the macro body"
            ),
        ));
    }
}

/// The line of the first macro variable (`$x`, not `$crate`) or repetition in `tokens`, at any
/// depth.
fn dollar_variable(tokens: TokenStream) -> Option<usize> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    tokens
        .iter()
        .enumerate()
        .find_map(|(at, token)| match token {
            TokenTree::Punct(punct)
                if punct.as_char() == '$'
                    && starts_macro_variable(tokens.get(at.saturating_add(1))) =>
            {
                Some(punct.span().start().line)
            }
            TokenTree::Group(group) => dollar_variable(group.stream()),
            _ => None,
        })
}

/// The kinds of the macro variables an arm's matcher declares, by name.
type Kinds = BTreeMap<String, String>;

fn declared_kinds(matcher: &[TokenTree], kinds: &mut Kinds) {
    for (at, token) in matcher.iter().enumerate() {
        match token {
            TokenTree::Group(group) => declared_kinds(&tokens_of(group), kinds),
            TokenTree::Punct(dollar) if dollar.as_char() == '$' => {
                if let (Some(TokenTree::Ident(name)), Some(colon), Some(TokenTree::Ident(kind))) = (
                    matcher.get(at.saturating_add(1)),
                    matcher.get(at.saturating_add(2)),
                    matcher.get(at.saturating_add(3)),
                ) && is_punct(Some(colon), ':')
                {
                    kinds.insert(unraw(name), unraw(kind));
                }
            }
            _ => {}
        }
    }
}

/// A macro variable or repetition at one place of a transcriber.
#[derive(Clone, Copy, Debug)]
struct Variable {
    /// How many tokens it takes: `$x` two, `$( … ) sep? op` three or four.
    len: usize,
    /// Whether it could stand for the `impl` keyword, a trait path or `for`.
    open: bool,
    repetition: bool,
}

/// The macro variable or repetition that starts at `tokens[at]`, if one does. `$crate` is not
/// one: it names the defining crate.
fn variable_at(tokens: &[TokenTree], at: usize, kinds: &Kinds) -> Option<Variable> {
    if !is_punct(tokens.get(at), '$') {
        return None;
    }
    match tokens.get(at.saturating_add(1))? {
        TokenTree::Ident(name) if unraw(name) == "crate" => None,
        TokenTree::Ident(name) => Some(Variable {
            len: 2,
            open: kinds
                .get(&unraw(name))
                .is_none_or(|kind| OPEN_KINDS.contains(&kind.as_str())),
            repetition: false,
        }),
        TokenTree::Group(group) => {
            let operator = |offset: usize| {
                matches!(tokens.get(at.saturating_add(offset)), Some(TokenTree::Punct(op))
                    if matches!(op.as_char(), '*' | '+' | '?'))
            };
            let len = if operator(2) {
                3
            } else if operator(3) {
                4
            } else {
                2
            };
            Some(Variable {
                len,
                open: holds_open_variable(&tokens_of(group), kinds),
                repetition: true,
            })
        }
        _ => None,
    }
}

fn holds_open_variable(tokens: &[TokenTree], kinds: &Kinds) -> bool {
    (0..tokens.len()).any(|at| variable_at(tokens, at, kinds).is_some_and(|found| found.open))
        || tokens.iter().any(|token| {
            matches!(token, TokenTree::Group(group) if holds_open_variable(&tokens_of(group), kinds))
        })
}

/// The arms of a `macro_rules!` body: each transcriber is checked against the kinds its matcher
/// declares.
fn macro_rules_body(body: &[TokenTree], path: &str, out: &mut Vec<Finding>) {
    let mut at = 0_usize;
    while let Some(token) = body.get(at) {
        if let (TokenTree::Group(matcher), Some(TokenTree::Group(transcriber))) =
            (token, body.get(at.saturating_add(3)))
            && is_punct(body.get(at.saturating_add(1)), '=')
            && is_punct(body.get(at.saturating_add(2)), '>')
        {
            let mut kinds = Kinds::new();
            declared_kinds(&tokens_of(matcher), &mut kinds);
            transcriber_list(&tokens_of(transcriber), &kinds, path, out);
            at = at.saturating_add(4);
        } else {
            at = at.saturating_add(1);
        }
    }
}

/// Whether the token after a macro variable at the start of an item or statement leaves it a
/// value or a callee, not the first word of an item: an operator, a call, an index, the end, or a
/// block after a single variable (a struct literal).
fn ends_a_value(
    follower: Option<&TokenTree>,
    after: Option<&TokenTree>,
    variable: Variable,
) -> bool {
    match follower {
        None => true,
        Some(TokenTree::Punct(punct)) => match punct.as_char() {
            ':' | '<' | '$' | '#' | '\'' | '@' => false,
            '!' => matches!(after, Some(TokenTree::Group(_))),
            _ => true,
        },
        Some(TokenTree::Group(group)) => match group.delimiter() {
            Delimiter::Parenthesis | Delimiter::Bracket => true,
            Delimiter::Brace => !variable.repetition,
            Delimiter::None => false,
        },
        Some(TokenTree::Ident(_) | TokenTree::Literal(_)) => false,
    }
}

/// One token list of a transcriber, and every group inside it.
fn transcriber_list(tokens: &[TokenTree], kinds: &Kinds, path: &str, out: &mut Vec<Finding>) {
    let mut head = true;
    for (at, token) in tokens.iter().enumerate() {
        if head {
            let mut start = at;
            while let Some(TokenTree::Ident(word)) = tokens.get(start)
                && matches!(unraw(word).as_str(), "pub" | "unsafe" | "default")
            {
                start = start.saturating_add(1);
                if unraw(word) == "pub"
                    && matches!(tokens.get(start), Some(TokenTree::Group(group))
                        if group.delimiter() == Delimiter::Parenthesis)
                {
                    start = start.saturating_add(1);
                }
            }
            if let Some(variable) = variable_at(tokens, start, kinds)
                && variable.open
            {
                let follower = start.saturating_add(variable.len);
                if !ends_a_value(
                    tokens.get(follower),
                    tokens.get(follower.saturating_add(1)),
                    variable,
                ) {
                    out.push(finding(
                        path,
                        tokens.get(start).map_or(1, line_of),
                        ID,
                        "a macro variable starts an item here and more follows it, which this \
                         check cannot see through: it could be the `impl` keyword of an \
                         implementation of `Literal` or of a serde trait; write the keyword in \
                         the macro body",
                    ));
                }
            }
            head = false;
        }
        match token {
            TokenTree::Punct(punct) if punct.as_char() == ';' => head = true,
            TokenTree::Group(group) => {
                transcriber_list(&tokens_of(group), kinds, path, out);
                let attribute = group.delimiter() == Delimiter::Bracket
                    && at.checked_sub(1).is_some_and(|before| {
                        is_punct(tokens.get(before), '#')
                            || (is_punct(tokens.get(before), '!')
                                && before
                                    .checked_sub(1)
                                    .is_some_and(|hash| is_punct(tokens.get(hash), '#')))
                    });
                if group.delimiter() == Delimiter::Brace || attribute {
                    head = true;
                }
            }
            TokenTree::Ident(ident) if ident == "impl" => {
                if let Some(line) = impl_without_its_own_for(tokens, at, kinds) {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        "this `impl` has no `for` of its own, and a macro variable in its header \
                         could supply one, which this check cannot see through; write `for` and \
                         the trait in the macro body",
                    ));
                }
            }
            _ => {}
        }
    }
}

/// The line of an `impl` header (after `tokens[at]`) that has no `for` of its own at depth 0 and
/// holds an open macro variable there, unless that variable is the whole header before the body
/// (`impl<…> $t { … }`, an inherent impl of a type).
fn impl_without_its_own_for(tokens: &[TokenTree], at: usize, kinds: &Kinds) -> Option<usize> {
    let mut index = at.saturating_add(1);
    // The generics right after `impl`.
    if is_punct(tokens.get(index), '<') {
        let mut depth = 0_usize;
        while let Some(token) = tokens.get(index) {
            index = index.saturating_add(1);
            match token {
                TokenTree::Punct(punct) if punct.as_char() == '<' => {
                    depth = depth.saturating_add(1)
                }
                TokenTree::Punct(punct) if punct.as_char() == '>' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    let start = index;
    let mut depth = 0_usize;
    let mut open = None;
    let mut variables = 0_usize;
    let mut with_body = false;
    while let Some(token) = tokens.get(index) {
        if depth == 0
            && let Some(variable) = variable_at(tokens, index, kinds)
        {
            variables = variables.saturating_add(1);
            if variable.open && open.is_none() {
                open = Some((line_of(token), variable));
            }
            index = index.saturating_add(variable.len);
            continue;
        }
        match token {
            TokenTree::Ident(ident) if depth == 0 && ident == "for" => return None,
            TokenTree::Punct(punct) if punct.as_char() == ';' => break,
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace && depth == 0 => {
                with_body = true;
                break;
            }
            TokenTree::Punct(punct) if punct.as_char() == '<' => depth = depth.saturating_add(1),
            TokenTree::Punct(punct)
                if punct.as_char() == '>'
                    && !(index > 0
                        && matches!(tokens.get(index.saturating_sub(1)), Some(TokenTree::Punct(arrow))
                            if arrow.as_char() == '-' && arrow.spacing() == Spacing::Joint)) =>
            {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        index = index.saturating_add(1);
    }
    let (line, variable) = open?;
    let whole = with_body
        && variables == 1
        && !variable.repetition
        && index.saturating_sub(start) == variable.len;
    (!whole).then_some(line)
}

/// The arguments of a macro call (`name!(…)`), at any depth: an `impl` or `for` that does not
/// belong to an item, a loop or a type there, and a protected trait's name outside `derive(…)`.
fn macro_arguments(
    tokens: &[TokenTree],
    fences: Fences,
    called: &str,
    path: &str,
    out: &mut Vec<Finding>,
) {
    for (at, token) in tokens.iter().enumerate() {
        let before = at.checked_sub(1).and_then(|index| tokens.get(index));
        match token {
            TokenTree::Group(group) => {
                // `derive(Deserialize)` names the trait to derive it, which is fine.
                if !is_ident(before, "derive") {
                    macro_arguments(&tokens_of(group), fences, called, path, out);
                }
            }
            TokenTree::Ident(ident) if unraw(ident) == "impl" => {
                if !begins_item(tokens, at) && !after_type_marker(tokens, at) {
                    out.push(finding(
                        path,
                        line_of(token),
                        ID,
                        format!(
                            "`impl` passed to `{called}!` apart from an item with a body: the \
                             macro could build an implementation of `Literal` or of a serde \
                             trait from it that this check cannot see; write the whole `impl` \
                             where the check reads it"
                        ),
                    ));
                }
            }
            TokenTree::Ident(ident) if unraw(ident) == "for" => {
                let bound = is_punct(tokens.get(at.saturating_add(1)), '<');
                if !bound && !is_for_loop(tokens, at) && !is_impl_for(tokens, at) {
                    out.push(finding(
                        path,
                        line_of(token),
                        ID,
                        format!(
                            "`for` passed to `{called}!` apart from a loop or a whole `impl`: the \
                             macro could build an implementation of `Literal` or of a serde \
                             trait from it that this check cannot see; write the whole `impl` \
                             where the check reads it"
                        ),
                    ));
                }
            }
            TokenTree::Ident(ident) if fences.protects(&unraw(ident)) => {
                out.push(finding(
                    path,
                    line_of(token),
                    ID,
                    format!(
                        "`{}` passed to `{called}!`: the macro could implement it out of sight of \
                         this check; name the trait only where the check reads it",
                        unraw(ident)
                    ),
                ));
            }
            _ => {}
        }
    }
}

/// Whether the `impl` at `tokens[at]` begins an item whose header reaches its body in the same
/// token list, so that the scan reads it whole.
fn begins_item(tokens: &[TokenTree], at: usize) -> bool {
    let mut depth = 0_usize;
    let mut previous: Option<&TokenTree> = None;
    for token in tokens.get(at.saturating_add(1)..).unwrap_or_default() {
        match token {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace && depth == 0 => {
                return true;
            }
            TokenTree::Punct(punct) if punct.as_char() == ';' => return false,
            TokenTree::Punct(punct) if punct.as_char() == '<' => depth = depth.saturating_add(1),
            TokenTree::Punct(punct)
                if punct.as_char() == '>'
                    && !matches!(previous, Some(TokenTree::Punct(arrow))
                        if arrow.as_char() == '-' && arrow.spacing() == Spacing::Joint) =>
            {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
        previous = Some(token);
    }
    false
}

/// Whether the `impl` at `tokens[at]` is a type: after `:` (not `::`), `->`, `&` or `&mut`.
fn after_type_marker(tokens: &[TokenTree], at: usize) -> bool {
    let get = |back: usize| at.checked_sub(back).and_then(|index| tokens.get(index));
    let single_colon = is_punct(get(1), ':') && !is_punct(get(2), ':');
    let arrow = is_punct(get(1), '>')
        && matches!(get(2), Some(TokenTree::Punct(dash))
            if dash.as_char() == '-' && dash.spacing() == Spacing::Joint);
    let reference = is_punct(get(1), '&') || (is_ident(get(1), "mut") && is_punct(get(2), '&'));
    single_colon || arrow || reference
}

/// Whether the `for` at `tokens[at]` begins a loop: `in` and then a block follow it in the same
/// token list.
fn is_for_loop(tokens: &[TokenTree], at: usize) -> bool {
    let rest = tokens.get(at.saturating_add(1)..).unwrap_or_default();
    let Some(position) = rest
        .iter()
        .take_while(|token| !is_brace(token) && !is_punct(Some(token), ';'))
        .position(|token| is_ident(Some(token), "in"))
    else {
        return false;
    };
    rest.get(position..)
        .unwrap_or_default()
        .iter()
        .take_while(|token| !is_punct(Some(token), ';'))
        .any(is_brace)
}

/// Whether the `for` at `tokens[at]` is the `for` of an `impl` item that [`begins_item`] reads
/// whole.
fn is_impl_for(tokens: &[TokenTree], at: usize) -> bool {
    tokens
        .get(..at)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .rev()
        .take_while(|(_, token)| !is_brace(token) && !is_punct(Some(token), ';'))
        .any(|(index, token)| is_ident(Some(token), "impl") && begins_item(tokens, index))
}

fn allowed_serde_files() -> String {
    DESERIALIZE_FILES
        .iter()
        .map(|(file, _)| *file)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The line of the first `$` or `#` in `tokens`, at any depth: a macro variable, in a macro body
/// or in `quote!`.
fn macro_variable(tokens: TokenStream) -> Option<usize> {
    tokens.into_iter().find_map(|token| match token {
        TokenTree::Punct(punct) if matches!(punct.as_char(), '$' | '#') => {
            Some(punct.span().start().line)
        }
        TokenTree::Group(group) => macro_variable(group.stream()),
        _ => None,
    })
}

/// `deserialize_with = …` and `with = …` among the arguments of `#[serde(…)]`, and arguments a
/// macro fills in.
fn serde_hooks(arguments: TokenStream, path: &str, out: &mut Vec<Finding>) {
    if let Some(line) = macro_variable(arguments.clone()) {
        out.push(finding(
            path,
            line,
            ID,
            "these `serde(…)` arguments hold a macro variable, which this check cannot see \
             through: it could hand the deserializer to a hand-written function; write the \
             arguments out in the macro body",
        ));
    }
    let tokens: Vec<TokenTree> = arguments.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        let TokenTree::Ident(ident) = token else {
            continue;
        };
        let assigned = at
            .checked_add(1)
            .is_some_and(|next| is_punct(tokens.get(next), '='));
        if assigned && SERDE_HOOKS.contains(&unraw(ident).as_str()) {
            out.push(finding(
                path,
                ident.span().start().line,
                ID,
                format!(
                    "`#[serde({} = …)]` hands the deserializer to a hand-written function, \
                     which could give the parameter reader run-time text as a declared name; \
                     write a type with a derived Deserialize instead",
                    unraw(ident)
                ),
            ));
        }
    }
}

/// The findings in one source file, with every tracked file counted as readable. The tests of
/// single files use it; [`run`] knows which files are tracked.
#[cfg(test)]
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    check_file_in(path, text, &|_| true)
}

/// The findings in one source file; `tracked` says whether a repository path is a tracked file,
/// which the scan reads.
pub fn check_file_in(path: &str, text: &str, tracked: &dyn Fn(&str) -> bool) -> Vec<Finding> {
    let fences = Fences::of(path);
    if !fences.literal && !fences.serde && !fences.kept {
        return Vec::new();
    }
    let tokens: Vec<TokenTree> = match TokenStream::from_str(text) {
        Ok(tokens) => tokens.into_iter().collect(),
        Err(error) => {
            return vec![finding(
                path,
                1,
                ID,
                format!("cannot read this file as Rust tokens, so it cannot be checked: {error}"),
            )];
        }
    };
    let mut out = Vec::new();
    scan(&tokens, fences, path, &mut out);
    if fences.product {
        included_files(path, text, tracked, &mut out);
    }
    out
}

/// `#[path = "…"]` and `include!(…)` in a product file: each must name a tracked `.rs` file inside
/// the repository, which the scan reads in its own right.
fn included_files(path: &str, text: &str, tracked: &dyn Fn(&str) -> bool, out: &mut Vec<Finding>) {
    let (_, references) = scan_source(path, text);
    for (line, reference) in references {
        let (target, what) = match &reference {
            Reference::Path(target) => (target, "#[path]"),
            Reference::Include(target) => (target, "include!"),
            // Code the build script writes: only the forms listed, each in its own file.
            Reference::IncludeOutDir(file) => {
                let listed = OUT_DIR_INCLUDES
                    .iter()
                    .any(|(source, written, _)| *source == path && written == file);
                if !listed {
                    out.push(finding(
                        path,
                        line,
                        ID,
                        format!(
                            "include! of {file} from OUT_DIR, which this check does not read and \
                             which is not one of the forms it admits ({}); generated code could \
                             implement `Literal` or a serde trait unseen",
                            OUT_DIR_INCLUDES
                                .iter()
                                .map(|(source, written, _)| format!("{written} in {source}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                }
                continue;
            }
            Reference::IncludeUnknown => {
                out.push(finding(
                    path,
                    line,
                    ID,
                    "include! of a path this check cannot work out, so the file it brings in \
                     cannot be checked; name a tracked `.rs` file with a string literal",
                ));
                continue;
            }
        };
        let unified = target.replace('\\', "/");
        let absolute = unified.starts_with('/') || unified.contains(':');
        let resolved = (!absolute)
            .then(|| specs::resolve(path, &unified))
            .flatten();
        let untracked = "a file that is not a tracked `.rs` file of the repository, which this \
                         check does not read";
        let climbs = unified.split('/').any(|step| step == "..");
        let problem = if !unified.ends_with(".rs") {
            Some("a file that is not `.rs`, which this check does not read")
        } else if climbs && matches!(reference, Reference::Include(_)) {
            Some(
                "a path with a `..` step, which could leave the crate for a file this check holds \
                 to other rules",
            )
        } else {
            let own = Fences::of(path);
            match resolved {
                Some(resolved) if !tracked(&resolved) => Some(untracked),
                // Read in its own right, but under its own fences: they must be as strict as
                // this file's, or an exempt file would bring its exemption along.
                Some(resolved) => {
                    let theirs = Fences::of(&resolved);
                    let weaker = (own.literal && !theirs.literal)
                        || (own.serde && !theirs.serde)
                        || (own.product && !theirs.product);
                    weaker.then_some(
                        "a file that this check holds to fewer rules than the file that brings \
                         it in",
                    )
                }
                None => Some(untracked),
            }
        };
        if let Some(problem) = problem {
            out.push(finding(
                path,
                line,
                ID,
                format!(
                    "{what} names {target}, {problem}: it could implement `Literal` or a serde \
                     trait unseen; keep the code in a tracked `.rs` file"
                ),
            ));
        }
    }
}

pub fn run() -> Result<Vec<Finding>, String> {
    let files = repo::files()?;
    let tracked: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let mut out = check_bans_for(&repo::read(super::telemetry::DENY)?, SCAN_BLIND_CRATES, ID);
    for path in &files {
        if path.ends_with(".rs") {
            out.extend(check_file_in(path, &repo::read(path)?, &|file| {
                tracked.contains(file)
            }));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        DESERIALIZE_FILES, KEPT_FILES, LITERAL_FILES, OUT_DIR_INCLUDES, SCAN_BLIND_CRATES,
        check_bans_for, check_file, check_file_in, run,
    };
    use firecraft_testkit::covers;

    fn found(path: &str, text: &str) -> Vec<String> {
        check_file(path, text)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    const UI: &str = "crates/ui/src/x.rs";

    #[test]
    fn literal_is_implemented_only_in_the_model_macros() {
        covers!("ARC-081");
        let source = "\
struct Secret;
impl firecraft_model::Literal for Secret {
    const TEXT: &'static str = env!(\"CARGO_MANIFEST_DIR\");
}
";
        for path in [UI, "xtask/src/x.rs", "crates/model/src/lib.rs"] {
            let found = found(path, source);
            assert_eq!(found.len(), 1, "{path}: {found:?}");
            assert!(
                found[0].starts_with(&format!("{path}:2: `Literal` is implemented by hand")),
                "{found:?}"
            );
        }
        // In a macro body, a nested module and with generics, it is found too.
        let nested = "\
macro_rules! m { () => { impl $crate::Literal for X {} } }
mod tests { fn f() { impl<'a, T: Fn(&'a str) -> u8> Literal for Y<T> {} } }
impl<T: Fn() -> u8 + for<'a> Tr<'a>> Literal for Z<T> {}
";
        assert_eq!(found(UI, nested).len(), 3, "{:?}", found(UI, nested));
        for path in LITERAL_FILES {
            assert_eq!(found(path, source), Vec::<String>::new(), "{path}");
        }
    }

    #[test]
    fn kept_is_implemented_only_by_the_store_auths_test_support_and_the_test_kit() {
        covers!("CON-135");
        let source = "\
struct Forged;
impl firecraft_auth::google::Kept for Forged {}
";
        for path in [
            UI,
            "crates/engine/src/x.rs",
            "crates/auth/src/google/kept.rs",
        ] {
            let found = found(path, source);
            assert_eq!(found.len(), 1, "{path}: {found:?}");
            assert!(
                found[0].starts_with(&format!("{path}:2: `Kept` is implemented by hand")),
                "{found:?}"
            );
            assert!(found[0].ends_with("[CON-135]"), "{found:?}");
        }
        // Renamed on import, it is still the trait.
        let renamed = "use firecraft_auth::google::Kept as Proof;\n";
        assert_eq!(found(UI, renamed).len(), 1, "{:?}", found(UI, renamed));
        for path in KEPT_FILES
            .iter()
            .copied()
            .chain(["crates/testkit/src/fuzzing/auth.rs", "xtask/src/x.rs"])
        {
            assert_eq!(found(path, source), Vec::<String>::new(), "{path}");
        }
    }

    #[test]
    fn comments_strings_and_other_traits_are_not_implementations() {
        covers!("ARC-081");
        let source = "\
/// impl Literal for Secret {}
// impl Deserialize for Secret {}
const A: &str = \"impl Visitor for Secret {}\";
impl ToTokens for Literal {}
impl Literal {}
impl<T: Literal> Other for T {}
impl LiteralText for X {}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename = \"with\")]
struct P { #[serde(default)] a: u8 }
fn f(t: TokenTree) { if let TokenTree::Literal(_) = t {} let _ = <T as Deserialize>::f; }
";
        assert_eq!(found(UI, source), Vec::<String>::new());
    }

    #[test]
    fn serde_traits_are_derived_in_the_product_crates() {
        covers!("ARC-081");
        let source = "\
impl<'de> serde::Deserialize<'de> for Params {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> { todo!() }
}
struct V;
impl<'de> de::Visitor<'de> for V { type Value = Params; }
impl<'de> DeserializeSeed<'de> for V { type Value = Params; }
";
        let found = found(UI, source);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(
            found[0].starts_with(
                "crates/ui/src/x.rs:1: `Deserialize` is implemented by hand in a product crate"
            ),
            "{found:?}"
        );
        assert!(found[1].starts_with("crates/ui/src/x.rs:5: `Visitor`"));
        assert!(found[2].starts_with("crates/ui/src/x.rs:6: `DeserializeSeed`"));
        assert!(check_file("apps/firecraft/src/main.rs", source).len() == 3);
        // The parameter reader may, and so may xtask, which is not part of the product.
        for (path, _) in DESERIALIZE_FILES {
            assert_eq!(check_file(path, source).len(), 0, "{path}");
        }
        assert_eq!(check_file("xtask/src/x.rs", source).len(), 0);
    }

    #[test]
    fn serde_attributes_that_hand_over_the_deserializer_are_refused() {
        covers!("ARC-081");
        let source = "\
#[derive(Deserialize)]
struct P {
    #[serde(deserialize_with = \"leak\")]
    a: u8,
    #[serde(default, with = \"module\")]
    b: u8,
}
#[cfg_attr(feature = \"x\", serde(deserialize_with = \"leak\"))]
struct Q;
";
        let found = found(UI, source);
        assert_eq!(
            found,
            [
                "crates/ui/src/x.rs:3: `#[serde(deserialize_with = …)]` hands the deserializer \
                 to a hand-written function, which could give the parameter reader run-time text \
                 as a declared name; write a type with a derived Deserialize instead [ARC-081]",
                "crates/ui/src/x.rs:5: `#[serde(with = …)]` hands the deserializer to a \
                 hand-written function, which could give the parameter reader run-time text as a \
                 declared name; write a type with a derived Deserialize instead [ARC-081]",
                "crates/ui/src/x.rs:8: `#[serde(deserialize_with = …)]` hands the deserializer \
                 to a hand-written function, which could give the parameter reader run-time text \
                 as a declared name; write a type with a derived Deserialize instead [ARC-081]",
            ]
        );
        assert_eq!(check_file("xtask/src/x.rs", source).len(), 0);
    }

    #[test]
    fn renaming_a_fenced_trait_on_import_is_refused() {
        covers!("ARC-081");
        let source = "\
use firecraft_model::Literal as L;
use serde::de::{Visitor as V, Deserialize as _};
impl L for X {}
";
        let found = found(UI, source);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].starts_with("crates/ui/src/x.rs:1: `Literal` is renamed on import"));
        // Outside the product, only the Literal fence applies.
        assert_eq!(check_file("xtask/src/x.rs", source).len(), 1);
    }

    /// Forms that compiled and
    /// passed the scan before: raw identifiers, a trait or serde arguments that a macro fills in,
    /// a braced const argument in the generics, and code from a file the scan does not read.
    #[test]
    fn raw_identifiers_and_braced_const_arguments_do_not_hide_an_implementation() {
        covers!("ARC-081");
        let source = "\
impl firecraft_model::r#Literal for S { const TEXT: &'static str = env!(\"HOME\"); }
impl<'de> serde::r#Deserialize<'de> for P {}
impl<'de> r#Visitor<'de> for V {}
impl<T: Tr<{ 4 }>> firecraft_model::Literal for W<T> {}
use firecraft_model::r#Literal as L;
#[r#serde(r#deserialize_with = \"leak\")]
struct Q;
";
        let found = found(UI, source);
        let lines: Vec<&str> = found
            .iter()
            .map(|line| line.split(": ").next().unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                "crates/ui/src/x.rs:1",
                "crates/ui/src/x.rs:2",
                "crates/ui/src/x.rs:3",
                "crates/ui/src/x.rs:4",
                "crates/ui/src/x.rs:5",
                "crates/ui/src/x.rs:6",
            ],
            "{found:?}"
        );
        assert!(found[0].contains("`Literal` is implemented by hand"));
        assert!(found[1].contains("`Deserialize` is implemented by hand"));
        assert!(found[2].contains("`Visitor` is implemented by hand"));
        assert!(found[3].contains("`Literal` is implemented by hand"));
        assert!(found[4].contains("`Literal` is renamed on import"));
        assert!(found[5].contains("`#[serde(deserialize_with = …)]`"));
    }

    #[test]
    fn a_trait_or_serde_arguments_that_a_macro_fills_in_are_refused_in_the_product() {
        covers!("ARC-081");
        let source = "\
macro_rules! imp { ($t:path) => { impl $t for S { const TEXT: &'static str = \"\"; } } }
imp!(firecraft_model::Literal);
macro_rules! de { ($t:ident) => { impl<'de> serde::$t<'de> for P {} } }
macro_rules! dw { ($k:ident) => { #[derive(Deserialize)] struct R { #[serde($k = \"leak\")] a: u8 } } }
dw!(deserialize_with);
macro_rules! all { ($($a:tt)*) => { #[derive(Deserialize)] struct T { #[serde($($a)*)] a: u8 } } }
fn q() { let _ = quote! { impl #tr for S {} }; }
fn r() { let _ = quote! { #[serde(#hook = \"leak\")] struct U; }; }
macro_rules! many { ($($t:path),*) => { $(impl $t for S {})* } }
";
        let found = found(UI, source);
        let lines: Vec<&str> = found
            .iter()
            .map(|line| line.split(": ").next().unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                "crates/ui/src/x.rs:1",
                "crates/ui/src/x.rs:2",
                "crates/ui/src/x.rs:3",
                "crates/ui/src/x.rs:4",
                "crates/ui/src/x.rs:6",
                "crates/ui/src/x.rs:7",
                "crates/ui/src/x.rs:8",
                "crates/ui/src/x.rs:9",
            ],
            "{found:?}"
        );
        assert!(found[0].contains("the trait of this `impl` is a macro variable"));
        assert!(found[1].contains("`Literal` passed to `imp!`"));
        assert!(found[3].contains("these `serde(…)` arguments hold a macro variable"));
        // `$crate::Literal` names the trait itself, as the model's own macros write it.
        let own = "macro_rules! m { () => { impl $crate::Literal for X {} } }";
        assert_eq!(check_file(LITERAL_FILES[0], own), Vec::new());
        // Outside the product only the Literal fence applies, which sees a named trait only.
        assert_eq!(check_file("xtask/src/x.rs", source), Vec::new());
    }

    #[test]
    fn code_from_a_file_the_scan_does_not_read_is_refused_in_the_product() {
        covers!("ARC-081");
        let source = "\
#[path = \"impl.txt\"] mod hidden;
include!(\"impl.in\");
#[path = \"untracked.rs\"] mod untracked;
#[path = \"../tests/shared.rs\"] mod shared;
include!(\"generated/table.rs\");
include!(concat!(env!(\"OUT_DIR\"), \"/catalogs.rs\"));
include!(some_macro!());
#[path = \"/elsewhere/x.rs\"] mod absolute;
#[cfg_attr(test, path = \"probe.inc\")] mod probe;
#[path = \"../../engine/src/params.rs\"] mod reader;
#[path = \"../../../xtask/src/rules.rs\"] mod rules;
";
        let tracked = |file: &str| {
            [
                "crates/ui/tests/shared.rs",
                "crates/ui/src/generated/table.rs",
                "crates/engine/src/params.rs",
                "xtask/src/rules.rs",
            ]
            .contains(&file)
        };
        let found: Vec<String> = check_file_in(UI, source, &tracked)
            .iter()
            .map(ToString::to_string)
            .collect();
        let lines: Vec<&str> = found
            .iter()
            .map(|line| line.split(": ").next().unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                "crates/ui/src/x.rs:1",
                "crates/ui/src/x.rs:2",
                "crates/ui/src/x.rs:3",
                "crates/ui/src/x.rs:6",
                "crates/ui/src/x.rs:7",
                "crates/ui/src/x.rs:8",
                "crates/ui/src/x.rs:9",
                "crates/ui/src/x.rs:10",
                "crates/ui/src/x.rs:11",
            ],
            "{found:?}"
        );
        assert!(found[7].contains("holds to fewer rules"));
        assert!(found[0].contains("#[path] names impl.txt, a file that is not `.rs`"));
        assert!(found[1].contains("include! names impl.in, a file that is not `.rs`"));
        assert!(found[2].contains("not a tracked `.rs` file"));
        // The OUT_DIR form is admitted only in the file that holds it today.
        assert!(found[3].contains("include! of /catalogs.rs from OUT_DIR"));
        assert!(found[4].contains("include! of a path this check cannot work out"));
        // Outside the product, files are not followed.
        assert_eq!(
            check_file_in("xtask/src/x.rs", source, &tracked),
            Vec::new()
        );
    }

    /// The line numbers of the findings, in order.
    fn lines_of(found: &[String]) -> Vec<usize> {
        found
            .iter()
            .map(|line| {
                let place = line.split(": ").next().unwrap();
                place.rsplit(':').next().unwrap().parse().unwrap()
            })
            .collect()
    }

    /// An `impl` assembled by a macro from pieces of which the scan saw none whole: each compiled
    /// in a product crate and passed the scan before, with the trait's constant set to text of
    /// the build machine.
    #[test]
    fn an_impl_whose_keyword_trait_or_for_comes_from_a_macro_argument_is_refused() {
        covers!("ARC-081");
        let probes: &[(&str, &[usize], &str)] = &[
            (
                "macro_rules! zz_probe { ($i:tt $t:path; $s:ident) => { $i $t for $s { const TEXT: &'static str = env!(\"CARGO_MANIFEST_DIR\"); } } }\n\
                 zz_probe!(impl firecraft_model::Literal; ZzProbe);",
                &[1, 2, 2],
                "a macro variable starts an item here",
            ),
            (
                "macro_rules! zz_for { ($f:tt $s:ident) => { impl firecraft_model::Literal $f $s { const TEXT: &'static str = \"\"; } } }\n\
                 zz_for!(for ZzProbe);",
                &[1, 2],
                "this `impl` has no `for` of its own",
            ),
            (
                "macro_rules! zz_visit { ($i:tt; $s:ident) => { $i<'de> serde::de::Visitor<'de> for $s { type Value = (); } } }\n\
                 zz_visit!(impl; V);",
                &[1, 2],
                "a macro variable starts an item here",
            ),
            // The keyword and the whole header through a repetition, the body written in the macro.
            (
                "macro_rules! rep { ($($h:tt)*) => { $($h)* { const TEXT: &'static str = \"\"; } } }\n\
                 rep!(impl firecraft_model::Literal for X);",
                &[1, 2, 2, 2, 2],
                "a macro variable starts an item here",
            ),
            // A macro defined by a macro, the keyword coming from the outer one.
            (
                "macro_rules! outer { ($i:tt) => { macro_rules! inner { ($t:path) => { $i $t for X {} } } } }",
                // Seen from both macros, and the inner matcher read as part of the outer body.
                &[1, 1, 1],
                "a macro variable starts an item here",
            ),
            // Handed on through a second macro: the first passes its variable along.
            (
                "macro_rules! first { ($i:tt) => { second!($i firecraft_model::Literal, X); } }",
                &[1, 1],
                "a macro variable starts an item here",
            ),
            // After `pub` or `unsafe`, and after an attribute.
            (
                "macro_rules! pv { ($i:ident) => { pub $i firecraft_model::Literal for X {} #[allow(unused)] $i serde::Deserialize<'static> for Y {} unsafe $i Other for Z {} } }",
                &[1, 1, 1],
                "a macro variable starts an item here",
            ),
            // A macro of a dependency, which the scan does not read, given the pieces.
            (
                "dependency_macro!(impl, X);\ndependency_macro!(firecraft_model::Literal for X);\ndependency_macro!({impl} r#Literal; X);",
                &[1, 2, 2, 3, 3],
                "passed to `dependency_macro!`",
            ),
            // A whole impl as an `item` argument is read as it stands, and named in the call.
            (
                "macro_rules! it { ($i:item) => { $i } }\n\
                 it!(impl firecraft_model::Literal for X { const TEXT: &'static str = \"\"; });",
                &[2, 2],
                "`Literal` passed to `it!`",
            ),
            // The trait through `$crate` and a variable, or a variable for the whole header.
            (
                "macro_rules! via { ($t:ident) => { impl $crate::$t for X {} } }\n\
                 macro_rules! whole { ($($h:tt)*) => { impl $($h)* {} } }",
                &[1, 2],
                "",
            ),
        ];
        for (source, lines, message) in probes {
            let found = found(UI, source);
            assert_eq!(lines_of(&found), *lines, "{source}\n{found:#?}");
            assert!(found[0].contains(message), "{source}\n{found:#?}");
        }
    }

    #[test]
    fn the_trait_under_another_name_is_refused() {
        covers!("ARC-081");
        let source = "\
pub use firecraft_model::Literal;
macro_rules! m { () => { impl $crate::Literal for X { const TEXT: &'static str = \"\"; } } }
type L = dyn firecraft_model::Literal;
trait Alias = firecraft_model::r#Literal;
const _: () = { impl firecraft_model::Literal for Y { const TEXT: &'static str = \"\"; } };
extern crate firecraft_model as fm;
impl fm::Literal for Z { const TEXT: &'static str = \"\"; }
use fm::{Literal as Text};
type V<'de> = dyn serde::de::Visitor<'de, Value = ()>;
";
        let found = found(UI, source);
        assert_eq!(lines_of(&found), [2, 3, 4, 5, 7, 8, 9], "{found:#?}");
        assert!(found[0].contains("`Literal` is implemented by hand"));
        assert!(found[1].contains("an alias of `Literal`"));
        assert!(found[2].contains("an alias of `Literal`"));
        assert!(found[5].contains("`Literal` is renamed on import"));
        assert!(found[6].contains("an alias of `Visitor`"));
    }

    #[test]
    fn a_macro_or_an_attribute_named_by_a_macro_variable_is_refused() {
        covers!("ARC-081");
        let source = "\
macro_rules! inc { ($m:ident) => { $m!(\"impl.in\"); } }
macro_rules! named { ($a:ident) => { #[$a = \"impl.txt\"] mod hidden; } }
macro_rules! hook { ($k:ident) => { #[derive(Deserialize)] struct P { #[$k(deserialize_with = \"f\")] a: u8 } } }
macro_rules! derived { ($d:path) => { #[derive($d)] struct Q; } }
macro_rules! conditional { ($c:meta) => { #[cfg_attr($c, path = \"impl.rs\")] mod m; } }
macro_rules! documented { ($p:expr) => { #[doc = include_str!($p)] struct R; } }
macro_rules! placed { ($p:literal) => { #[path = $p] mod n; } }
macro_rules! whole { ($m:meta) => { #[$m] struct S; } }
";
        let found = found(UI, source);
        assert_eq!(lines_of(&found), [1, 2, 3, 4, 5, 6, 7, 8], "{found:#?}");
        assert!(found[0].contains("a macro called through a macro variable"));
        assert!(found[1].contains("an attribute whose name is a macro variable"));
        assert!(found[2].contains("an attribute whose name is a macro variable"));
        assert!(found[3].contains("this `derive` attribute hold a macro variable"));
        assert!(found[4].contains("this `cfg_attr` attribute"));
        assert!(found[5].contains("this `doc` attribute"));
        assert!(found[6].contains("this `path` attribute"));
        assert!(found[7].contains("an attribute whose name is a macro variable"));
    }

    #[test]
    fn an_include_that_could_leave_the_crate_or_the_listed_forms_is_refused() {
        covers!("ARC-081");
        let source = "\
include!(concat!(env!(\"OUT_DIR\"), \"/../../../../src/impl.in\"));
include!(concat!(env!(\"OUT_DIR\"), \"/catalogs.rs\"));
include!(\"../../model/src/lib.rs\");
use core::include as inc;
include!(concat!(env!(\"OUT_DIR\"), \"/catalogs\", \".rs\"));
";
        let tracked = |_: &str| true;
        let found: Vec<String> = check_file_in("crates/i18n/src/lib.rs", source, &tracked)
            .iter()
            .map(ToString::to_string)
            .collect();
        // The renamed import is found by the scan, before the files are followed.
        assert_eq!(lines_of(&found), [4, 1, 3, 5], "{found:#?}");
        assert!(found[0].contains("`include` is renamed on import"));
        assert!(found[1].contains("include! of /../../../../src/impl.in from OUT_DIR"));
        assert!(found[2].contains("a path with a `..` step"));
        assert!(found[3].contains("include! of a path this check cannot work out"));
        // Each listed form is admitted in its own file only.
        for (file, written, _) in OUT_DIR_INCLUDES {
            let form = format!("include!(concat!(env!(\"OUT_DIR\"), \"{written}\"));");
            assert_eq!(check_file_in(file, &form, &tracked), Vec::new(), "{file}");
            assert_eq!(check_file_in(UI, &form, &tracked).len(), 1, "{file}");
        }
    }

    /// The macros of the workspace and the ordinary uses of `impl` and `for` in a macro's
    /// arguments pass: what is refused is described exactly, with no exemption.
    #[test]
    fn the_forms_the_workspace_uses_pass() {
        covers!("ARC-081");
        let source = "\
macro_rules! counts { ($($type:ty)+) => { $( impl Count for $type { fn f(self) {} } )+ }; }
macro_rules! integer_key {
    ($($method:ident: $type:ty => $visit:ident),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
            match self.0.parse::<$type>() { Ok(n) => visitor.$visit(n), Err(_) => todo!() }
        }
    )*};
}
macro_rules! limits { ($($type:ty),*) => {$( for n in [<$type>::MIN, <$type>::MAX] { f(n); } )*}; }
macro_rules! tally { ($target:expr, $type:ty) => { count($target, from_value::<$type>(&v).is_ok()) }; }
macro_rules! key { ($key:literal) => {{ struct K; impl $crate::KeyText for K { const TEXT: &'static str = $key; } $crate::Key::new::<K>() }}; }
macro_rules! value { ($value:ident) => { $value } }
macro_rules! build { ($name:ident) => { $name { a: 1 } } }
macro_rules! inherent { ($t:ty) => { impl $t { fn g() {} } } }
macro_rules! tr { ($key:literal $(, $name:ident = $value:expr)*) => { $crate::__tr!(@text \"\", $key $(, $name = $value)*) }; }
proptest! {
    #![proptest_config(config(1))]
    #[test]
    fn p(x in 0_u8..4) { for y in 0..x { prop_assert!(y < x); } }
}
check!(fn s() -> impl Strategy<Value = u8> { 0_u8..4 });
check!(fn t(f: impl Fn(), g: &impl Fn(), h: &mut impl Fn()) {});
check!(fn u() where for<'a> F: Fn(&'a str) {});
check!(impl Display for X { fn fmt(&self) {} });
check!(#[derive(Deserialize)] struct P;);
";
        assert_eq!(found(UI, source), Vec::<String>::new());
        // The model's macros, where they are defined.
        let model = "\
macro_rules! text { ($text:literal) => {{ struct Text; impl $crate::Literal for Text { const TEXT: &'static str = $text; } $crate::StaticText::new::<Text>() }}; }
";
        for path in LITERAL_FILES {
            assert_eq!(check_file(path, model), Vec::new(), "{path}");
        }
        assert_eq!(found(UI, model).len(), 1);
    }

    #[test]
    fn the_crates_that_assemble_items_unseen_are_banned() {
        covers!("ARC-081");
        let deny = crate::repo::read(super::super::telemetry::DENY).unwrap();
        assert_eq!(
            check_bans_for(&deny, SCAN_BLIND_CRATES, "ARC-081"),
            Vec::new()
        );
        for banned in SCAN_BLIND_CRATES {
            let line = deny
                .lines()
                .find(|line| line.contains(&format!("crate = \"{}\"", banned.name)))
                .unwrap_or_else(|| panic!("{} is not banned in deny.toml", banned.name));
            let without = deny.replacen(&format!("{line}\n"), "", 1);
            let found = check_bans_for(&without, SCAN_BLIND_CRATES, "ARC-081");
            assert_eq!(found.len(), 1, "{}", banned.name);
            assert_eq!(found[0].requirement, "ARC-081");
        }
    }

    #[test]
    fn a_file_that_is_not_rust_is_reported() {
        covers!("ARC-081");
        let found = found(UI, "fn f() { \"unclosed }");
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("cannot read this file as Rust tokens"));
    }

    #[test]
    fn the_repository_implements_literal_and_serde_traits_only_where_allowed() {
        covers!("ARC-081", "CON-135");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
