# Shipped catalogs

One TOML file per language, named by its BCP 47 tag in canonical form (`fr.toml`, `pt-BR.toml`,
`zh-Hant.toml`). The build turns them into static tables; the format is described in the crate
documentation (`src/lib.rs`).

There are none yet: the catalogs arrive with the languages of UX-347. English needs no catalog,
and the pseudo-language `en-XA` is generated from the English text (feature `pseudo`).
