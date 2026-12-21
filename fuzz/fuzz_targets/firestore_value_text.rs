//! The fuzz target `firestore_value_text`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::firestore_value_text`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::firestore_value_text(data);
});
