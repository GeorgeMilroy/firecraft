//! The signer against a known answer and the keys it must refuse.
//!
//! The keys below were generated for this test file with OpenSSL (`genpkey`), and the expected
//! signature was made by OpenSSL from the same key and message: a second, independent
//! implementation of RS256. No key here belongs to any account.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::string_slice,
    reason = "test code: slices of hexadecimal ASCII"
)]

use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use firecraft_model::{Category, SecretBytes};
use firecraft_ports::{SealedSigningKey, Signer};
use firecraft_testkit::covers;

use super::{
    DesktopSigner, KEY_NOT_ACCEPTED, MAX_RSA_BITS, MIN_RSA_BITS, UNKNOWN_SEALED_KEY, accepted_size,
    key_pair,
};

/// The PEM block labels, assembled so that no line of this file is itself a key header.
const BEGIN: &str = concat!("-----", "BEGIN ", "PRIVATE", " KEY", "-----");
const END: &str = concat!("-----", "END ", "PRIVATE", " KEY", "-----");
const BEGIN_RSA: &str = concat!("-----", "BEGIN ", "RSA PRIVATE", " KEY", "-----");
const END_RSA: &str = concat!("-----", "END ", "RSA PRIVATE", " KEY", "-----");

/// A 2048-bit RSA key in PKCS #8, generated for this file.
const RSA_2048: &str = "\
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQDWL4Fm8nOoi9vA\n\
I6KPcVbB9ocbmgaBuourMq7taRVNBvvSuIUG183I0g45Nil/C0LDl2vwZzRN6z56\n\
P7YlggfN9PAba2BXK3heE/asiaOAzLG6Pto5F0Arxb9zQysD1MEBd+La1lnHSYAA\n\
yM8jVYvOetKZ60a8TY+yWE6iqqXm0bhDCNCiPAIs1+5tdUjTwPawH9RK9HsZJ4rk\n\
l5TRj8oFnsnxd3ZpwspGWZmnFx2l2cR126bT6UCn+V6jwe6vQP/pH3K5Cj3u0kX7\n\
7RsXIX3PeKfnfwEAwxDQYOkr0MsNx2uvKXpKJ7Ui7hpwxi6WRs1Dkw+0OwVOe0P8\n\
ZNc+JSLjAgMBAAECggEALCULay/ydZ0p1C6kDSODiaOpkh9LUwajTcw68JS1frQ/\n\
R92fEVt+PvNIWjNXFye3gX+ekCR9S8f+Dw09mfp0aFcg+83ERAMiImXD9CjEKcJG\n\
qUfWC2lG4R63SGbiIT6C7y4J9Ce0xlXYS5EX3ET/9TUsXev3nszvnocD4hQA8JMN\n\
ZCdjLHRk6uEuZ3LuR+O74TK+Yg4YsYx34lYuxqJvzIexejGwGvfE++5aaVGPzSmo\n\
/qeMfM6ZlKeuq93iFYhyIYSziS18gfDB7pwgPPz5RkLYz972S8HuK2/4QqfLKlmT\n\
q413H3EmBOZA562lYoC9Wd/uY0jx1SWFdxsvWQX8EQKBgQD0whg8lF383xJkQXHR\n\
GV72Zudzc4iwzZBOO+RqeTCycsKFCRBdo1ad9Vf/p4f6486hRlZsAo6nirOpDVDu\n\
Ls7GUJvXgBsBPB23V0IgBgaBtP8v22V7Eg6qiN+lq/MPgT6HBY442H2rayM0DYas\n\
rIl7o/aw3y9NPrP6y2k903hMEwKBgQDgBe7lFC1ZOr3Uh4Jx0+lV2RrSB3wc70LL\n\
r+3Pw/hJLqsk8lmAkK0Cot/XPWRWwlthClgq61+6E8gYi/9iD5zASpgmVeckEh3G\n\
KE0JUR9qJ98ecgyTU+DCUwZ+2ysg1mgfw2OA9JKwdeY20Eo5UBvWX6aGIq2ZVofZ\n\
mNRvWQsH8QKBgGFBEpJXvfTxyoQNwST9+M7d2s/0M3dVZya/A6cPGrt9gC+Oh3M9\n\
qPhA+cN7FTwq8vsAUOzAI2ENaxAcW3EZJk6EzzfVDmXyNjiYsoy4+DLn8ZJZkjxR\n\
04QNuRhCd+VMTMUn/vg1hdHsU2OmkEHimQqI/0gOluQRq0BXPS007xMDAoGAG/qB\n\
uJiJhWBhvv5hm0fFF5Sy1dJbfN2g8QF66PznsHQkqcuexADNqsueuyoOsws5EGiT\n\
VGDrJrk7v10UuzGJ+TYXxInsAURF9a6o2GYKT17Fbe7+hRPvuTVXVVaYD1TX0ke7\n\
0Ko6+9DtvKDM9FV99IsjqBMCrWjyNIny1ik/yHECgYBkWSwoK1S+lH2X2Bl4LtUf\n\
22Iq+4gV3/4IKXhbhnx8YN2Blah9Vfg3TAxSHE/LZ8cOMEkt0+PuCqFXjd7Czog9\n\
EQfDanQsqL+ayoe+ZUdlMJzvYnTC0wD1P10x110nw+kEWmWE1LPa4phm6WTLBnZb\n\
g0iSFykTzGFCi+5HDfIX4A==\n\
";

/// A 1024-bit RSA key in PKCS #8, generated for this file: below the accepted range.
const RSA_1024: &str = "\
MIICdwIBADANBgkqhkiG9w0BAQEFAASCAmEwggJdAgEAAoGBALZrxtYxYw0c7pcM\n\
x+IfOPrsu208pQ5TCMfPPdYrVxzh4RTarHNUIkZNMScrsH1PqkVTAUK/MjzqDpMg\n\
SYbh6p7v89phF3u1A04C4QJ2fIppsJhkuQtN8alNa7vdMhLAGtfxx/SgouD36urO\n\
AYu8eNw3OUFvYEJ/KgIh9CWQkbhdAgMBAAECgYB/9Zv1VZFIenn2JLX1LLeYdASI\n\
/Jg/MwmetwWGPMKPdPag3T9IasTcEXugIWpcjExA8peYzWsdBYWRuH07Cy+6eiIt\n\
gAWe8DKolDNIf5tLKPBN9S1x2FRRXCI563UNZi79ad2KiAnOeF8VVTW+kWflnS9H\n\
FYAYm3ZHRTFeXmdo4QJBAPJzDwdqvK4XoAt1dFQiZHoc2Kb+BH38F++shRNGZb2P\n\
DK6bWEw3t+/SMBJ+DR483Cp4ga6mclD5I4P/uXcNi4kCQQDAndZY8GU0V2b7kdHS\n\
m+7QtnFXhoTZwmG+2HfIe+mI/spcbyvk13geInFkBHH/n47MUsa7T+Dx3CSUc3KI\n\
Zu01AkEAl5drcTbCzJOHBUMmPijW7Cc3K4quIlvKV5hmCHw+xvw3cME+v0EjZ/bj\n\
Cdz4tMxW2NNKOnpmBc0Q8MqnGxJECQJACWSpG1U92juY7hPCY77u+oarKFWLDQOJ\n\
uMDdto00alXikHdrcJGBbhbH6NS+qnShhh1TS7cthR3zOroWj8hVMQJBAOzfCNCQ\n\
9VEz2jQuVnbbup4dnDlriAnY3b+24dH4hKpeAbPGezol4IAdnVChpOc84V45c2DU\n\
Lmja0TWNDmWJzmA=\n\
";

/// The same 1024-bit key in the PKCS #1 form ("RSA PRIVATE KEY"), which is not PKCS #8.
const RSA_1024_PKCS1: &str = "\
MIICXQIBAAKBgQC2a8bWMWMNHO6XDMfiHzj67LttPKUOUwjHzz3WK1cc4eEU2qxz\n\
VCJGTTEnK7B9T6pFUwFCvzI86g6TIEmG4eqe7/PaYRd7tQNOAuECdnyKabCYZLkL\n\
TfGpTWu73TISwBrX8cf0oKLg9+rqzgGLvHjcNzlBb2BCfyoCIfQlkJG4XQIDAQAB\n\
AoGAf/Wb9VWRSHp59iS19Sy3mHQEiPyYPzMJnrcFhjzCj3T2oN0/SGrE3BF7oCFq\n\
XIxMQPKXmM1rHQWFkbh9OwsvunoiLYAFnvAyqJQzSH+bSyjwTfUtcdhUUVwiOet1\n\
DWYu/WndiogJznhfFVU1vpFn5Z0vRxWAGJt2R0UxXl5naOECQQDycw8HaryuF6AL\n\
dXRUImR6HNim/gR9/BfvrIUTRmW9jwyum1hMN7fv0jASfg0ePNwqeIGupnJQ+SOD\n\
/7l3DYuJAkEAwJ3WWPBlNFdm+5HR0pvu0LZxV4aE2cJhvth3yHvpiP7KXG8r5Nd4\n\
HiJxZARx/5+OzFLGu0/g8dwklHNyiGbtNQJBAJeXa3E2wsyThwVDJj4o1uwnNyuK\n\
riJbyleYZgh8Psb8N3DBPr9BI2f24wnc+LTMVtjTSjp6ZgXNEPDKpxsSRAkCQAlk\n\
qRtVPdo7mO4TwmO+7vqGqyhViw0DibjA3baNNGpV4pB3a3CRgW4Wx+jUvqp0oYYd\n\
U0u3LYUd8zq6Fo/IVTECQQDs3wjQkPVRM9o0LlZ227qeHZw5a4gJ2N2/tuHR+ISq\n\
XgGzxns6JeCAHZ1QoaTnPOFeOXNg1C5o2tE1jQ5lic5g\n\
";

/// A P-256 key in PKCS #8, generated for this file: not an RSA key.
const EC_P256: &str = "\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgkOpDTTGWt0A/Hb+R\n\
ZY2P4h+BIDpALUnTWoG1CFW5cMOhRANCAATTo17sqTe91FZfcIoARR1mTlpZs6qt\n\
czUfQ0hm/ICTGN2p2EnklSc0d4UmSdHSMzj29teD95dNGyVvIgQYBhfw\n\
";

/// The message of the known answer.
const MESSAGE: &[u8] = b"firecraft RS256 known answer";

/// OpenSSL's RS256 signature of [`MESSAGE`] with [`RSA_2048`] (`openssl dgst -sha256 -sign`).
const SIGNATURE: &str = "\
32b590e57c94e61c3b045e02aa95bdd3fd0d83ffed5c810aa83e95e3a35de9968c97448286d451be04e492d9a9d62e37\
532208cbef74716ce824327e80a05d67d28adf6d6da48fdafac2191d8e560d8f0207fc2b89aaf8d6ffd155195ac8c257\
236b8e1806d7d71be73e2fc60f86bab18902f1d63fb680a1691410a51480a15a40d65dd70dff31f3ff805b9ccfff4a64\
64180ac05b01011277e7f905fcaf841cd9e93a5d0a218e44312e76077903720c79c6add8a06ac01b95fa848edbaa94e8\
584069146e2af670f42ad4868d93ee4746d89287e2a14384387f0044e9f1094e431d7b7fb76bc7bb1009fb650c1014a1\
c15806e3a4c30be2b6b7e02a5f146860\
";

fn pem(begin: &str, body: &str, end: &str) -> SecretBytes {
    SecretBytes::new(format!("{begin}\n{body}{end}\n").into_bytes())
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect()
}

fn wait<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

#[test]
fn signs_rs256_as_an_independent_implementation_does() {
    // RS256 is deterministic: the same key and message give the same signature in every
    // correct implementation, so OpenSSL's signature is the known answer.
    covers!("ARC-023", "CON-012", "LOC-018");
    let signer = DesktopSigner::new();
    let sealed = wait(signer.import(pem(BEGIN, RSA_2048, END))).unwrap();
    let signature = wait(signer.sign(&sealed, MESSAGE)).unwrap();
    assert_eq!(signature, hex(SIGNATURE));
    // Signing again opens the sealed key again and gives the same answer (CON-012).
    assert_eq!(wait(signer.sign(&sealed, MESSAGE)).unwrap(), signature);

    // The verify half: the signature holds for the message and fails for a changed one.
    let public = key_pair(&sealed.as_bytes()[1..]).unwrap();
    let verifier =
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, public.public_key().as_ref());
    verifier.verify(MESSAGE, &signature).unwrap();
    assert!(
        verifier
            .verify(b"firecraft RS256 known answeR", &signature)
            .is_err()
    );
    let mut altered = signature.clone();
    altered[0] ^= 1;
    assert!(verifier.verify(MESSAGE, &altered).is_err());
}

#[test]
fn refuses_keys_outside_the_accepted_sizes_and_forms() {
    covers!("CON-010", "ARC-023");
    let signer = DesktopSigner::new();
    for refused in [
        pem(BEGIN, RSA_1024, END),
        pem(BEGIN_RSA, RSA_1024_PKCS1, END_RSA),
        pem(BEGIN, EC_P256, END),
        SecretBytes::new(b"not a key".to_vec()),
        SecretBytes::new(Vec::new()),
        pem(BEGIN, "!!!!\n", END),
    ] {
        let error = wait(signer.import(refused)).unwrap_err();
        assert_eq!(error.code(), KEY_NOT_ACCEPTED);
        assert_eq!(error.category(), Category::InvalidInput);
        // No fact, so no byte of what was given.
        assert!(error.facts().is_empty());
    }
    assert!(!accepted_size(MIN_RSA_BITS - 1));
    assert!(accepted_size(MIN_RSA_BITS));
    assert!(accepted_size(MAX_RSA_BITS));
    assert!(!accepted_size(MAX_RSA_BITS + 1));
}

#[test]
fn signs_only_with_sealed_keys_of_its_own_and_never_shows_them() {
    covers!("ARC-023", "SEC-005");
    let signer = DesktopSigner::new();
    for foreign in [
        SealedSigningKey::from_bytes(Vec::new()),
        SealedSigningKey::from_bytes(b"FAKESIGN".to_vec()),
        SealedSigningKey::from_bytes(vec![2, 0x30, 0x82]),
    ] {
        let error = wait(signer.sign(&foreign, MESSAGE)).unwrap_err();
        assert_eq!(error.code(), UNKNOWN_SEALED_KEY);
    }
    // The right version byte with bytes that are not a key.
    let broken = SealedSigningKey::from_bytes(vec![1, 0x30, 0x00]);
    assert_eq!(
        wait(signer.sign(&broken, MESSAGE)).unwrap_err().code(),
        KEY_NOT_ACCEPTED
    );
    let sealed = wait(signer.import(pem(BEGIN, RSA_2048, END))).unwrap();
    let shown = format!("{sealed:?}");
    assert!(shown.starts_with("SealedSigningKey(<"), "{shown}");
    assert!(!shown.contains("MII"), "{shown}");
}
