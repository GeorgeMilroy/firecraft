//! `SHA256SUMS` (REL-010): the SHA-256 of every other file in the output directory, one line each
//! in the form `sha256sum` writes and checks (`<64 hex digits><two spaces><name>`), sorted by name.
//! On Windows the same file is checked with `Get-FileHash`, and on macOS with `shasum -a 256 -c`.

use sha2::{Digest as _, Sha256};

use super::{OUT_DIR, SUMS_FILE};
use crate::repo;

/// The hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The text of `SHA256SUMS` for `files` (name and bytes).
pub fn render(files: &[(String, Vec<u8>)]) -> Result<String, String> {
    let mut lines: Vec<String> = Vec::new();
    for (name, bytes) in files {
        if name.contains(['\n', '\r', '/', '\\']) || name.is_empty() {
            return Err(format!("`{name}` cannot be listed in {SUMS_FILE}"));
        }
        lines.push(format!("{}  {name}\n", sha256_hex(bytes)));
    }
    lines.sort_by(|a, b| a.get(66..).cmp(&b.get(66..)));
    Ok(lines.concat())
}

/// What is wrong with `sums` for `files`: a file not listed, listed but missing, or whose hash
/// differs, and a line that is not in the form above.
pub fn check(sums: &str, files: &[(String, Vec<u8>)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut listed: Vec<&str> = Vec::new();
    for line in sums.lines() {
        let Some((hash, name)) = line.split_once("  ") else {
            problems.push(format!("`{line}` is not `<hash>  <name>`"));
            continue;
        };
        let hex = hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !hex {
            problems.push(format!(
                "the hash of {name} is not 64 lower-case hex digits"
            ));
            continue;
        }
        if listed.contains(&name) {
            problems.push(format!("{name} is listed twice"));
        }
        listed.push(name);
        match files.iter().find(|(file, _)| file == name) {
            None => problems.push(format!("{name} is listed but missing")),
            Some((_, bytes)) if sha256_hex(bytes) != hash => {
                problems.push(format!("{name} does not have the listed SHA-256"));
            }
            Some(_) => {}
        }
    }
    for (name, _) in files {
        if !listed.contains(&name.as_str()) {
            problems.push(format!("{name} is not listed"));
        }
    }
    problems
}

fn read_artifacts() -> Result<Vec<(String, Vec<u8>)>, String> {
    let dir = repo::path(OUT_DIR)?;
    let mut files = Vec::new();
    for (name, path) in super::artifacts(&dir)? {
        if name == SUMS_FILE {
            continue;
        }
        let bytes = super::read(&path, &name)?;
        files.push((name, bytes));
    }
    if files.is_empty() {
        return Err(format!("{OUT_DIR} holds no artifact to list"));
    }
    Ok(files)
}

/// `package sums`.
pub fn write() -> Result<(), String> {
    let files = read_artifacts()?;
    let text = render(&files)?;
    let path = super::out_dir()?.join(SUMS_FILE);
    super::write(&path, text.as_bytes(), SUMS_FILE)?;
    print!("{text}");
    println!("wrote {OUT_DIR}/{SUMS_FILE} ({} files)", files.len());
    Ok(())
}

/// `package verify sums`.
pub fn verify() -> Result<(), String> {
    let files = read_artifacts()?;
    let path = repo::path(OUT_DIR)?.join(SUMS_FILE);
    let sums = String::from_utf8(super::read(&path, SUMS_FILE)?)
        .map_err(|_| format!("{SUMS_FILE} is not UTF-8"))?;
    let problems = check(&sums, &files);
    if problems.is_empty() {
        println!("{SUMS_FILE} matches all {} files", files.len());
        Ok(())
    } else {
        Err(format!(
            "verify sums: {SUMS_FILE} does not match the artifacts:\n  {}",
            problems.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{check, render, sha256_hex};
    use firecraft_testkit::covers;

    fn files() -> Vec<(String, Vec<u8>)> {
        vec![
            (String::from("b.zip"), b"bee".to_vec()),
            (String::from("a.dmg"), b"abc".to_vec()),
        ]
    }

    #[test]
    fn lists_every_file_sorted_in_the_form_sha256sum_checks() {
        covers!("REL-010");
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let text = render(&files()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("  a.dmg"), "{text}");
        assert!(lines[1].ends_with("  b.zip"));
        assert!(check(&text, &files()).is_empty());
        assert!(render(&[(String::from("x\ny"), Vec::new())]).is_err());
    }

    #[test]
    fn a_changed_missing_unlisted_or_malformed_entry_is_found() {
        covers!("REL-010");
        let text = render(&files()).unwrap();
        let mut changed = files();
        changed[0].1.push(b'!');
        assert_eq!(
            check(&text, &changed),
            ["b.zip does not have the listed SHA-256"]
        );
        assert_eq!(check(&text, &files()[..1]), ["a.dmg is listed but missing"]);
        let mut more = files();
        more.push((String::from("c.exe"), Vec::new()));
        assert_eq!(check(&text, &more), ["c.exe is not listed"]);
        assert!(!check("nonsense\n", &[]).is_empty());
        assert!(!check(&text.to_uppercase(), &files()).is_empty());
    }
}
