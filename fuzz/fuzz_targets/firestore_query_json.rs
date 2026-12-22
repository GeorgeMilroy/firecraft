//! The fuzz target `firestore_query_json`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::firestore_query_json`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::firestore_query_json(data);
});
