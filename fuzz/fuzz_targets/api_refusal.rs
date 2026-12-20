//! The fuzz target `api_refusal`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::api_refusal`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::api_refusal(data);
});
