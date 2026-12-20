//! The fuzz target `pasted_token`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::pasted_token`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::pasted_token(data);
});
