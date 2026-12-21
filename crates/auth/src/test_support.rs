//! What the tests of several modules share: synthetic key files, and a way to run the futures of
//! the fakes.
//!
//! Every key here is made up when the test runs: a PKCS #8 outline around numbers that are not a
//! key (see `pkcs8::tests::synthetic_pkcs8`). Nothing here can sign, and no key is committed.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};

use firecraft_model::SecretBytes;
use firecraft_ports::fakes::FakeClock;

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

/// Runs a future built on the fakes whose only waits are sleeps on `clock`: whenever it has
/// nothing else to do, the clock moves on to the nearest sleep's deadline, and no further, as
/// virtual time passes.
pub(crate) fn run_advancing<F: Future>(clock: &FakeClock, future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    for _ in 0..10_000 {
        let flag = Arc::new(Woken::default());
        let waker = Waker::from(Arc::clone(&flag));
        if let Poll::Ready(output) = future.as_mut().poll(&mut Context::from_waker(&waker)) {
            return output;
        }
        if !flag.0.load(Ordering::SeqCst) {
            let nearest = clock
                .nearest_sleeper()
                .expect("the future waits for something other than the clock");
            clock.advance(nearest);
        }
    }
    panic!("the future did not finish");
}

/// Records that a waker was used.
#[derive(Default)]
struct Woken(AtomicBool);

impl Wake for Woken {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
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

/// A proof of a write, for the tests of this crate alone: the store's own proof is the only one
/// outside them (see [`crate::google::kept`]).
pub struct TestKept;

impl crate::google::kept::Kept for TestKept {}
