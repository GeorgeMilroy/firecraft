//! The fuzz target `renewal_answer`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::renewal_answer`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::renewal_answer(data);
});
