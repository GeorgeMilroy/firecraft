//! The fuzz target `firestore_pasted_query`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::firestore_pasted_query`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::firestore_pasted_query(data);
});
