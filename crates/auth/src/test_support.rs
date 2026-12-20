//! What the tests of several modules share: synthetic key files, and a way to run the futures of
//! the fakes.
//!
//! Every key here is made up when the test runs: a PKCS #8 outline around numbers that are not a
//! key (see `pkcs8::tests::synthetic_pkcs8`). Nothing here can sign, and no key is committed.

use std::future::Future;

use firecraft_model::SecretBytes;

pub(crate) use crate::pkcs8::tests::synthetic_pem;

/// The service account of the tests, in a synthetic project.
pub(crate) const CLIENT_EMAIL: &str = "fc-test@demo-project.iam.gserviceaccount.com";

/// The project of the tests.
pub(crate) const PROJECT_ID: &str = "demo-project";

/// A JSON value for [`key_file_json`].
pub(crate) enum J<'a> {
    /// A string, escaped as JSON.
    S(&'a str),
    /// JSON text, written as it is.
    Raw(&'a str),
}

/// A key file with `members`, in order. The names and the `service_account` value are passed
/// apart from each other, so that no source line looks like a real key file.
pub(crate) fn key_file_json(members: &[(&str, J<'_>)]) -> String {
    let mut out = String::from("{\n");
    for (index, (name, value)) in members.iter().enumerate() {
        if index > 0 {
            out.push_str(",\n");
        }
        let mut quoted = Vec::new();
        crate::json::write_string(&mut quoted, name);
        out.push_str("  ");
        out.push_str(std::str::from_utf8(&quoted).unwrap());
        out.push_str(": ");
        match value {
            J::S(text) => {
                let mut quoted = Vec::new();
                crate::json::write_string(&mut quoted, text);
                out.push_str(std::str::from_utf8(&quoted).unwrap());
            }
            J::Raw(text) => out.push_str(text),
        }
    }
    out.push_str("\n}\n");
    out
}

/// The members of a well-formed key file with `pem` as its key, as Google writes them.
pub(crate) fn key_file_members(pem: &str) -> Vec<(&'static str, J<'_>)> {
    vec![
        ("type", J::S("service_account")),
        ("project_id", J::S(PROJECT_ID)),
        ("private_key_id", J::S("0123456789abcdef")),
        ("private_key", J::S(pem)),
        ("client_email", J::S(CLIENT_EMAIL)),
        ("client_id", J::S("100000000000000000001")),
        (
            "auth_uri",
            J::S("https://accounts.google.com/o/oauth2/auth"),
        ),
        ("token_uri", J::S("https://oauth2.googleapis.com/token")),
        ("universe_domain", J::S("googleapis.com")),
    ]
}

/// A well-formed key file with a synthetic key of `bits` bits.
pub(crate) fn key_file(bits: u32) -> (String, String) {
    let pem = synthetic_pem(bits, 11);
    let file = key_file_json(&key_file_members(&pem));
    (file, pem)
}

/// `text` as a buffer that erases itself.
pub(crate) fn secret(text: &str) -> SecretBytes {
    SecretBytes::new(text.as_bytes().to_vec())
}

/// Runs a future built on the fakes, which never wait.
pub(crate) fn run<F: Future>(future: F) -> F::Output {
    firecraft_ports::fakes::block_on(future).expect("the fakes never wait")
}

/// The base64 body of `pem`, without its armour and line breaks.
pub(crate) fn pem_body(pem: &str) -> String {
    pem.lines()
        .filter(|line| !line.starts_with("-----"))
        .collect()
}

/// Whether `shown` holds any run of `window` characters of `secret`.
pub(crate) fn shows_part_of(shown: &str, secret: &str, window: usize) -> bool {
    let secret: Vec<char> = secret.chars().collect();
    secret
        .windows(window)
        .any(|part| shown.contains(&part.iter().collect::<String>()))
}
