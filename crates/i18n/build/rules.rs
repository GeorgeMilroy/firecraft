//! The rules for the files of a catalog directory. The build script applies them, and the crate's
//! tests include this file too, so that each rule is tested without running a build.

use std::fs;
use std::path::{Path, PathBuf};

use icu_locale_core::LanguageIdentifier;

/// The `.toml` files of `dir`, sorted. A subdirectory, or a `.toml` extension in another letter
/// case, is an error rather than being skipped: either would otherwise leave a catalog out of the
/// build without a word. Other files, such as a `README.md`, are left alone.
pub(crate) fn catalog_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    let listing =
        fs::read_dir(dir).map_err(|error| format!("cannot list {}: {error}", dir.display()))?;
    for item in listing {
        let item = item.map_err(|error| format!("cannot list {}: {error}", dir.display()))?;
        let path = item.path();
        let kind = item
            .file_type()
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        if kind.is_dir() {
            return Err(format!(
                "{}: a catalog directory holds no subdirectories; put each catalog directly in {}",
                path.display(),
                dir.display()
            ));
        }
        let Some(extension) = path.extension() else {
            continue;
        };
        if extension == "toml" {
            files.push(path);
        } else if extension.eq_ignore_ascii_case("toml") {
            return Err(format!(
                "{}: write the extension of a catalog in lower case, `.toml`",
                path.display()
            ));
        }
    }
    files.sort();
    Ok(files)
}

/// The language tag a catalog file is named by, and its base language. The name must be a
/// well-formed BCP 47 tag, written in its canonical form (`pt-BR`, not `pt_br`), so that what the
/// file is called is exactly what `resolve` and the plural rules see. English needs no catalog.
pub(crate) fn file_tag(path: &Path) -> Result<(String, String), String> {
    let file = path.display();
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| format!("{file}: the file name is not a language tag"))?;
    if stem.eq_ignore_ascii_case("en") {
        return Err(format!(
            "{file}: English is the language of the keys and needs no catalog"
        ));
    }
    let Ok(parsed) = LanguageIdentifier::try_from_str(stem) else {
        return Err(format!(
            "{file}: the file name `{stem}` is not a well-formed BCP 47 language tag; name a \
             catalog by its tag, such as `pt-BR.toml`"
        ));
    };
    let canonical = parsed.to_string();
    if canonical != stem {
        return Err(format!(
            "{file}: write the language tag of the file name in its canonical form, \
             `{canonical}.toml`"
        ));
    }
    Ok((canonical, parsed.language.to_string()))
}
