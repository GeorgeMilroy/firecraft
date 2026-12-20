//! The fuzz target `oauth_client_file`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::oauth_client_file`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::oauth_client_file(data);
});
