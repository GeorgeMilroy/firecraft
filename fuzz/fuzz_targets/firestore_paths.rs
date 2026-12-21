//! The fuzz target `firestore_paths`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::firestore_paths`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::firestore_paths(data);
});
