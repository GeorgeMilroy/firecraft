//! The words in which the drive-letter contract test reports what Windows gave (KC-398).
//!
//! The test itself (`crates/platform-native/tests/drives.rs`) maps drive letters, so it runs only
//! on the fresh runners of continuous integration. What it prints must say what the system gave
//! without naming anything of the machine, so a final path is reduced to one word of a closed
//! set here, where it can be tested on every machine without mapping anything.

/// The prefix of a path in its verbatim form, as the system gives a final path.
const VERBATIM: &str = r"\\?\";

/// The letters tried for a mapping, from `Z` down. `A` to `C` are never tried: the first two
/// are kept for floppy drives by old habit, the third is the system drive.
pub const LETTERS: [char; 23] = [
    'Z', 'Y', 'X', 'W', 'V', 'U', 'T', 'S', 'R', 'Q', 'P', 'O', 'N', 'M', 'L', 'K', 'J', 'I', 'H',
    'G', 'F', 'E', 'D',
];

/// The first letter of [`LETTERS`] that is not in `taken`, compared without regard to case.
#[must_use]
pub fn free_letter(taken: &[char]) -> Option<char> {
    LETTERS
        .into_iter()
        .find(|letter| !taken.iter().any(|other| other.eq_ignore_ascii_case(letter)))
}

/// What a final path is, as far as KC-398 asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalForm {
    /// `\\?\<the mapped letter>:\…`: the system kept the letter that was mapped.
    SameLetter,
    /// `\\?\<another letter>:\…`: the drive the mapping stands for.
    OtherLetter,
    /// `\\?\UNC\…`: a share.
    Share,
    /// `\\?\Volume{…}\…`: a volume without a letter.
    Volume,
    /// Anything else.
    Other,
}

impl FinalForm {
    /// The word printed for it.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::SameLetter => "same letter",
            Self::OtherLetter => "other letter",
            Self::Share => "share",
            Self::Volume => "volume",
            Self::Other => "other",
        }
    }
}

/// Whether `text` starts with `prefix`, without regard to ASCII case.
fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

/// The drive letter of `path` when it is `<letter>:\…`.
#[must_use]
pub fn drive_letter(path: &str) -> Option<char> {
    let mut chars = path.chars();
    match (chars.next(), chars.next(), chars.next()) {
        (Some(letter), Some(':'), Some('\\')) if letter.is_ascii_alphabetic() => Some(letter),
        _ => None,
    }
}

/// The form of `final_path`, a final path as the system gives it, for a file reached through
/// the drive letter `mapped`.
#[must_use]
pub fn classify(final_path: &str, mapped: char) -> FinalForm {
    let Some(rest) = final_path.strip_prefix(VERBATIM) else {
        return FinalForm::Other;
    };
    if starts_with_ignoring_case(rest, r"UNC\") {
        return FinalForm::Share;
    }
    if starts_with_ignoring_case(rest, "Volume{") {
        return FinalForm::Volume;
    }
    match drive_letter(rest) {
        Some(letter) if letter.eq_ignore_ascii_case(&mapped) => FinalForm::SameLetter,
        Some(_) => FinalForm::OtherLetter,
        None => FinalForm::Other,
    }
}

/// What the adapter's `inspect` made of a location reached through the drive letter `mapped`,
/// as the words printed after `inspect: `. `answer` is the real path it gave, or the code of the
/// error it refused with; `target` is the file's own real path on the drive the mapping stands
/// for, when there is one.
#[must_use]
pub fn inspect_words(answer: Result<&str, &str>, mapped: char, target: Option<&str>) -> String {
    match answer {
        Err(code) => format!("refused ({code})"),
        Ok(real) if target.is_some_and(|target| target.eq_ignore_ascii_case(real)) => {
            String::from("real path on the target drive")
        }
        Ok(real)
            if drive_letter(real).is_some_and(|letter| letter.eq_ignore_ascii_case(&mapped)) =>
        {
            String::from("same letter")
        }
        Ok(_) => String::from("another path"),
    }
}

#[cfg(test)]
mod tests {
    use super::{FinalForm, LETTERS, classify, drive_letter, free_letter, inspect_words};
    use crate::covers;

    #[test]
    fn a_free_letter_is_the_highest_one_not_taken() {
        // The test maps letters from Z down and never one that exists: a letter of the machine
        // is never re-pointed.
        covers!("SEC-126");
        assert_eq!(free_letter(&[]), Some('Z'));
        assert_eq!(free_letter(&['Z', 'y']), Some('X'));
        assert_eq!(free_letter(&['C', 'D']), Some('Z'));
        assert_eq!(free_letter(&LETTERS), None);
        let lower: Vec<char> = LETTERS.iter().map(char::to_ascii_lowercase).collect();
        assert_eq!(free_letter(&lower), None);
        // A, B and C are never offered.
        assert!(!LETTERS.contains(&'A') && !LETTERS.contains(&'B') && !LETTERS.contains(&'C'));
    }

    #[test]
    fn a_final_path_is_reduced_to_one_word_of_a_closed_set() {
        // KC-398: the line says what Windows gave without naming a folder, a user or a host.
        covers!("SEC-126");
        let cases = [
            (r"\\?\Z:\folder\gcloud.cmd", FinalForm::SameLetter),
            (r"\\?\z:\folder\gcloud.cmd", FinalForm::SameLetter),
            (r"\\?\C:\Users\someone\gcloud.cmd", FinalForm::OtherLetter),
            (r"\\?\UNC\localhost\C$\folder\gcloud.cmd", FinalForm::Share),
            (r"\\?\unc\server\share\gcloud.cmd", FinalForm::Share),
            (
                r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\gcloud.cmd",
                FinalForm::Volume,
            ),
            (r"\\?\GLOBALROOT\Device\Mup\gcloud.cmd", FinalForm::Other),
            (r"C:\folder\gcloud.cmd", FinalForm::Other),
            (r"\\server\share\gcloud.cmd", FinalForm::Other),
            (r"\\?\", FinalForm::Other),
            (r"\\?\Z:", FinalForm::Other),
            ("", FinalForm::Other),
        ];
        for (path, form) in cases {
            assert_eq!(classify(path, 'Z'), form, "{path}");
        }
        let words: Vec<&str> = [
            FinalForm::SameLetter,
            FinalForm::OtherLetter,
            FinalForm::Share,
            FinalForm::Volume,
            FinalForm::Other,
        ]
        .map(FinalForm::word)
        .to_vec();
        assert_eq!(
            words,
            ["same letter", "other letter", "share", "volume", "other"]
        );
        assert_eq!(drive_letter(r"D:\x"), Some('D'));
        assert_eq!(drive_letter("D:x"), None);
        assert_eq!(drive_letter(r"1:\x"), None);
    }

    #[test]
    fn what_inspect_answered_is_said_in_words_that_name_no_path() {
        covers!("SEC-126");
        let target = Some(r"C:\Users\someone\folder\gcloud.cmd");
        assert_eq!(
            inspect_words(Ok(r"c:\users\someone\folder\gcloud.cmd"), 'Z', target),
            "real path on the target drive"
        );
        assert_eq!(
            inspect_words(Ok(r"Z:\gcloud.cmd"), 'Z', target),
            "same letter"
        );
        assert_eq!(
            inspect_words(Ok(r"z:\Users\someone\folder\gcloud.cmd"), 'Z', None),
            "same letter"
        );
        assert_eq!(
            inspect_words(Ok(r"E:\elsewhere\gcloud.cmd"), 'Z', target),
            "another path"
        );
        assert_eq!(
            inspect_words(Err("auth.gcloud.location_not_local"), 'Z', target),
            "refused (auth.gcloud.location_not_local)"
        );
    }
}
