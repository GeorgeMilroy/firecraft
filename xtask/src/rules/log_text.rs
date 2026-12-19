//! ARC-081: the two fences that the log facility's guarantee rests on, which the type system
//! cannot draw by itself. Every tracked `.rs` file is read as Rust tokens, so comments, doc
//! comments and string literals never count, and nested items, macro bodies and test modules do.
//!
//! - **`Literal` is implemented only by the model's macros.** `StaticText`, `ErrorCode` and the
//!   names of facts are built from `firecraft_model::Literal::TEXT`, a constant, so no value met
//!   at run time can become one; but a hand-written implementation could still take a constant
//!   that the macros refuse, such as `env!("CARGO_MANIFEST_DIR")`, which is text of the build
//!   machine. An `impl … Literal for …` may therefore appear only in [`LITERAL_FILES`], the files
//!   that hold `text!`, `package_version!` and `error_code!`.
//! - **Parameter types are read only through derived code.** The parameter reader
//!   (`crates/engine/src/params.rs`) turns the `&'static str` that a type's `Deserialize` hands
//!   it into a `DeclaredName`: through `de::Error::missing_field` and `duplicate_field`, and
//!   through the field and variant lists of `deserialize_struct` and `deserialize_enum`. Derived
//!   code passes only the names the type declares; hand-written code could pass run-time text
//!   made static (finding N-L2 of the WP4b review). Hand-written code can reach the reader's
//!   deserializer, or the error type of its accessors, in only these ways, each refused in the
//!   product's crates (every `.rs` file under [`PRODUCT_DIRS`]) outside [`DESERIALIZE_FILES`]:
//!   an `impl … Deserialize for …`, `impl … DeserializeSeed for …` or `impl … Visitor for …`,
//!   and the serde attributes `deserialize_with` and `with`, which hand the deserializer to a
//!   function. `#[derive(Deserialize)]` is fine. The fence covers every product crate, not only
//!   the engine: any crate that depends on the engine can implement `Command`, and a parameter
//!   type's fields can be types of any crate it depends on.
//!
//! A trait renamed on import (`use firecraft_model::Literal as L;`) would hide an implementation
//! from both checks, so renaming one of these traits is refused wherever its fence applies.
//!
//! What a token scan cannot see: an implementation written by a declarative macro whose trait
//! arrives as a `$path` argument, and code that a build script generates. Neither exists; the
//! review of a change that adds one is the fence.

use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

use super::{Finding, finding};
use crate::repo;

const ID: &str = "ARC-081";

/// The files that may implement `Literal`: the macros that build compile-time text.
pub const LITERAL_FILES: &[&str] = &["crates/model/src/literal.rs", "crates/model/src/error.rs"];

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

/// Which fences apply to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Fences {
    literal: bool,
    serde: bool,
}

impl Fences {
    fn of(path: &str) -> Self {
        Self {
            literal: !LITERAL_FILES.contains(&path),
            serde: PRODUCT_DIRS.iter().any(|dir| path.starts_with(dir))
                && !DESERIALIZE_FILES.iter().any(|(file, _)| *file == path),
        }
    }
}

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c)
}

fn is_ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if ident == name)
}

/// The trait named in the `impl` header that starts after `tokens[at]`, if the header has `for`:
/// the last identifier before `for` outside angle brackets, with its line.
fn implemented_trait(tokens: &[TokenTree], at: usize) -> Option<(String, usize)> {
    let mut depth = 0_usize;
    let mut last: Option<(String, usize)> = None;
    let mut previous: Option<&TokenTree> = None;
    for token in tokens.get(at.checked_add(1)?..)? {
        match token {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => return None,
            TokenTree::Punct(punct) if punct.as_char() == ';' => return None,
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
                last = Some((ident.to_string(), ident.span().start().line));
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
            TokenTree::Ident(ident) if fences.serde && ident == "serde" => {
                if let Some(TokenTree::Group(arguments)) = next
                    && arguments.delimiter() == Delimiter::Parenthesis
                {
                    serde_hooks(arguments.stream(), path, out);
                }
            }
            TokenTree::Ident(ident) if ident == "impl" => {
                let Some((name, line)) = implemented_trait(tokens, at) else {
                    continue;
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
                let renamed = (fences.literal && ident == "Literal")
                    || (fences.serde && SERDE_TRAITS.iter().any(|name| ident == name));
                if renamed {
                    out.push(finding(
                        path,
                        ident.span().start().line,
                        ID,
                        format!(
                            "`{ident}` is renamed on import, which would hide an \
                             implementation of it from this check; use the trait by its name"
                        ),
                    ));
                }
            }
            _ => {}
        }
    }
}

fn allowed_serde_files() -> String {
    DESERIALIZE_FILES
        .iter()
        .map(|(file, _)| *file)
        .collect::<Vec<_>>()
        .join(", ")
}

/// `deserialize_with = …` and `with = …` among the arguments of `#[serde(…)]`.
fn serde_hooks(arguments: TokenStream, path: &str, out: &mut Vec<Finding>) {
    let tokens: Vec<TokenTree> = arguments.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        let TokenTree::Ident(ident) = token else {
            continue;
        };
        let assigned = at
            .checked_add(1)
            .is_some_and(|next| is_punct(tokens.get(next), '='));
        if assigned && SERDE_HOOKS.iter().any(|hook| ident == hook) {
            out.push(finding(
                path,
                ident.span().start().line,
                ID,
                format!(
                    "`#[serde({ident} = …)]` hands the deserializer to a hand-written function, \
                     which could give the parameter reader run-time text as a declared name; \
                     write a type with a derived Deserialize instead"
                ),
            ));
        }
    }
}

/// The findings in one source file.
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    let fences = Fences::of(path);
    if !fences.literal && !fences.serde {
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
    out
}

pub fn run() -> Result<Vec<Finding>, String> {
    let mut out = Vec::new();
    for path in repo::files()? {
        if path.ends_with(".rs") {
            out.extend(check_file(&path, &repo::read(&path)?));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{DESERIALIZE_FILES, LITERAL_FILES, check_file, run};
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

    #[test]
    fn a_file_that_is_not_rust_is_reported() {
        covers!("ARC-081");
        let found = found(UI, "fn f() { \"unclosed }");
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("cannot read this file as Rust tokens"));
    }

    #[test]
    fn the_repository_implements_literal_and_serde_traits_only_where_allowed() {
        covers!("ARC-081");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
