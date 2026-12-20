//! The fuzz target `store_records`. The rules it checks are those of
//! `firecraft_testkit::fuzzing::store_records`.

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let _ = firecraft_testkit::fuzzing::store_records(data);
});
