//! The fuzz target `http_body`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::http_body`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::http_body(data);
});
