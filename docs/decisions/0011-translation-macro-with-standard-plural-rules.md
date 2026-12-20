# ADR-0011 · A small translation macro with standard plural rules

| | |
| --- | --- |
| Status | Proposed |
| Date | 2026-12-19 |

## Context

Every user-facing string goes through one translation layer ([PRD-018](../specs/001-product.md)).
The architecture fixes how that layer is used ([ARC-070 to ARC-074](../specs/002-architecture.md)):

- the English text is the key;
- messages with variable parts use named placeholders and plural rules, never concatenation;
- a test fails on hard-coded text in the `ui` crate.

English is required from M0. Ten languages are required from M11 (UX-347), with these rules:

- catalogs are checked for missing keys, unused keys and placeholder differences (UX-348);
- English shows for any string a catalog lacks;
- the language changes without a restart.

The web build has no file or network access for catalogs, so they are compiled into the program.

The M11 languages need more than "one" and "other". Under the current Unicode plural rules (CLDR), Spanish, Brazilian Portuguese, French and Italian use a third form, `many`, for numbers such as one million. Japanese, Korean and Chinese use one form. Polish and Russian, likely later, use four.

Four ways were compared on 2026-12-19, building the same three messages in four languages for the desktop and for WebAssembly:

- `fluent-bundle` 0.16;
- `rust-i18n` 4.2;
- a gettext-style crate (`tr` 0.1 with `rspolib`);
- a small macro of our own.

## Decision

FireCraft uses **its own `tr!` macro, with plural categories from `icu_plurals`** (the ICU4X implementation of the CLDR rules), in a small `i18n` crate at the bottom of the workspace, which the interface and the CLI both use:

- `tr!("Connected to {project}", project = name)` looks up the English text in the current language's catalog, and fills named placeholders.
- `tr!(one: "Delete {count} document", other: "Delete {count} documents", count = n)` chooses the plural form for `n` in that language. The key is the English `other` form. A plain call with an argument named `count` does not compile, so a count cannot skip the plural rules.
- An optional context separates two meanings of one English word.
- Catalogs are one TOML file per language. A plural message lists its forms by CLDR category (`one`, `few`, `many`, `other`).
- The build converts the catalogs into static, sorted tables in the program. Nothing is parsed or read from disk at run time.
- A missing string falls back to English, then to the key itself. A plural message that lacks the form a number needs falls back to English as a whole.
- A requested language is matched by exact tag, then with subtags removed from the end, then by the script that a Chinese region implies, then by base language, where a language with several catalogs names its default. English is the last resort.
- The pseudo-language `en-XA` is not a catalog. Behind a `pseudo` feature, its text is generated from the English text when it is looked up: letters are accented, the text is wrapped in brackets and padded to at least 40% longer, and placeholders, brace escapes and the English choice of plural form are left as they are. It is therefore complete for every message without upkeep, is offered to no user, and is compiled only into builds that turn the feature on, such as tests.

Three checks enforce the rules:

1. At compile time, `tr!` rejects a placeholder without an argument, and an argument without a placeholder.
2. A test reads the `ui` crate's sources and fails, with file and line, on any string literal passed to an interface text function or constructor outside `tr!` (ARC-074).
3. A test collects every `tr!` key and fails on:
   - an unused catalog key;
   - a translation whose placeholders differ from English;
   - a plural message missing a form that the language needs.

   A missing key fails only for catalogs marked complete.

## Consequences

- **Translators see English sentences, not invented identifiers,** and developers write the English text where it is shown.
- **Plurals are correct for every M11 language,** including the `many` form of Spanish, Portuguese, French and Italian, and for any later language CLDR covers.
- **The cost is small.** Measured inside an egui WebAssembly build, the macro and `icu_plurals` add about 15 KB after Brotli compression, well inside ARC-065. The dependency is one maintained ICU4X crate family under the Unicode-3.0 license, which is on the license allow list.
- **We own the code:** about two hundred lines, the two tests, and the catalog tooling. In return, the checks are exactly what UX-348 and ARC-074 ask for.
- **Translation platforms support PO best.** If FireCraft uses one, it may need an import and export step between TOML and PO.
- **The literal test misses text that passes through a variable or a helper before reaching the interface.** Review covers that; a stricter rule (every literal in the `ui` crate is translated or explicitly marked as data) can be added if gaps appear.
- **Dates, times and numbers are not part of this layer;** they belong to the formatting module of ARC-072.

## Alternatives considered

- **Fluent (`fluent-bundle`, or `fluent-templates` or `i18n-embed` on top of it).** It has a rich message syntax and is widely used. Rejected:
  - message keys must be identifiers, so the English text cannot be the key;
  - its plural rules come from an older CLDR version that lacks `many` for four M11 languages;
  - it parses catalogs at start and was the largest option measured (about 23 KB after Brotli).
- **`rust-i18n`.** Uses the English text as key and embeds catalogs at compile time. Rejected: it has no plural rules, so a plural would be chosen by hand-written conditions, which is wrong for Polish and for the `many` form; its macros pull in a large set of build-time crates.
- **gettext style (`tr` with `rspolib`).** English message IDs and PO files, which translators know. Rejected:
  - plural rules are formulas written into each catalog rather than standard categories;
  - the current crates silently drop translations in two cases found during the comparison: a PO catalog loaded from memory, and the standard spacing of the plural-forms header;
  - the pure-Rust `gettext` reader has had no release since 2019.
- **The same macro with `intl_pluralrules`.** Smaller (about 6 KB after Brotli). Rejected for the same outdated CLDR data as Fluent. It also needs a hand-written fallback from `pt-BR` and `zh-Hans` to their base language.

## Revisions before acceptance

This record was changed in place while it was Proposed. Each change is listed here, so that the
owner accepts the record knowing what it first said.

- 2026-12-19: the record first gave the plural call as `tr!("Delete {count} documents", count = n)`,
  with the English singular written beside it. Before any code followed it, the call became
  `tr!(one: …, other: …, count = n)`, so that a count cannot skip the plural rule, and the
  fallback of a plural message that lacks a form was added.
