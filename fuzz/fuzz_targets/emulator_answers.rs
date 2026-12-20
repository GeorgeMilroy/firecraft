//! The fuzz target `emulator_answers`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::emulator_answers`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::emulator_answers(data);
});
