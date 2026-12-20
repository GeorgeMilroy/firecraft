//! The fuzz target `token_info`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::token_info`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::token_info(data);
});
